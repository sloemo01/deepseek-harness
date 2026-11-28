//! `dsh desktop-host`: the Host child supervised by the native desktop shell.
//! Oracle: `apps/desktop-host/src/index.ts` and its `authentication.ts`.
//!
//! The production protocol stays external: the shell reaches this Host only
//! over its owned loopback HTTP listener, authenticated by the private
//! credential received on the inherited control socket.

use crate::desktop_remote::install_desktop_remote;
use crate::runtime_boot::{
    RuntimeBoot, RuntimeBootOptions, boot_profile, discover_install_directory, harness_home,
};
use dsh_host::{
    HostOptions, HostState,
    authentication::DesktopAdmission,
    control::{self, HostEvent, ShellMessage},
    rpc::RpcRouter,
    serve_until,
    shutdown::{PROCESS_SHUTDOWN_TIMEOUT, Trigger, shutdown},
};
use std::path::PathBuf;
use std::{process::ExitCode, sync::Arc};
use tokio::{
    io::BufReader,
    net::unix::{OwnedReadHalf, OwnedWriteHalf},
    sync::{Mutex, oneshot},
};
use uuid::Uuid;

const DESKTOP_PEER: &str = "desktop-owner";

struct Events(Mutex<OwnedWriteHalf>);

impl Events {
    async fn send(&self, event: HostEvent) -> Result<(), control::FrameError> {
        control::write_frame(&mut *self.0.lock().await, &event.encode()).await
    }
}

fn boot_options(
    runtime_dir: Option<PathBuf>,
    project_dir: Option<PathBuf>,
) -> anyhow::Result<RuntimeBootOptions> {
    let home = harness_home(None)?;
    let install_directory = runtime_dir.unwrap_or_else(discover_install_directory);
    let profile_directory = project_dir.unwrap_or_else(|| home.join("profiles").join("desktop"));
    Ok(RuntimeBootOptions {
        // The Desktop surface embeds the Web application with browser handoff
        // disabled and an owned ephemeral loopback listener.
        args: vec![
            "--no-open".into(),
            "--host".into(),
            "127.0.0.1".into(),
            "--port".into(),
            "0".into(),
        ],
        cwd: profile_directory.clone(),
        home,
        install_directory,
        overlays: Vec::new(),
        required_entries: None,
        profile_directory: Some(profile_directory),
        profile_name: "desktop".into(),
    })
}

async fn finish_interrupted_boot(
    boot: tokio::task::JoinHandle<anyhow::Result<RuntimeBoot>>,
    events: &Events,
    trigger: Trigger,
) -> anyhow::Result<ExitCode> {
    // A dropped boot future can leave a partially mounted Cordis runtime owned
    // by the loader. Startup is always allowed to settle, then unwound.
    let outcome = boot.await;
    let error = match outcome {
        Ok(Ok(runtime)) => {
            runtime.shutdown().await;
            None
        }
        Ok(Err(error)) => Some(error),
        Err(error) => Some(anyhow::anyhow!("profile boot task failed to join: {error}")),
    };
    if matches!(trigger, Trigger::Natural(0)) {
        let _ = events.send(HostEvent::ShutdownComplete).await;
    }
    match error {
        Some(error) => Err(error),
        None => Ok(ExitCode::SUCCESS),
    }
}

/// Wait for profile activation while still honoring shell shutdown and process
/// signals. Other control requests are deferred until activation completes,
/// matching the oracle whose controllers install only after `runProfile` resolves.
async fn wait_for_boot(
    mut boot: tokio::task::JoinHandle<anyhow::Result<RuntimeBoot>>,
    reader: &mut BufReader<OwnedReadHalf>,
    events: &Events,
    signals: &mut crate::Signals,
) -> anyhow::Result<Result<RuntimeBoot, ExitCode>> {
    loop {
        let interrupted = tokio::select! {
            biased;
            joined = &mut boot => {
                let outcome = joined.map_err(|error| anyhow::anyhow!("profile boot task failed to join: {error}"))?;
                return Ok(Ok(outcome?));
            }
            code = signals.wait() => Some(Trigger::Signal(code)),
            message = next_message(reader) => match message {
                Ok(Some(ShellMessage::Shutdown)) => Some(Trigger::Natural(0)),
                Ok(None) | Err(_) => Some(Trigger::Natural(1)),
                Ok(Some(_)) => None,
            },
        };
        if let Some(trigger) = interrupted {
            return Ok(Err(finish_interrupted_boot(boot, events, trigger).await?));
        }
    }
}

pub async fn run(
    signals: crate::Signals,
    runtime_dir: Option<PathBuf>,
    project_dir: Option<PathBuf>,
) -> anyhow::Result<ExitCode> {
    // SAFETY: the desktop shell installs a socket we own at this fd; nothing
    // else in this process uses it.
    let stream = unsafe { control::transport::adopt(control::transport::CHILD_CONTROL_FD) }
        .map_err(|error| anyhow::anyhow!("desktop control channel is unavailable: {error}"))?;
    let (read, write) = stream.into_split();
    let events = Arc::new(Events(Mutex::new(write)));
    let mut reader = BufReader::new(read);
    events
        .send(HostEvent::Starting {
            run_id: Uuid::new_v4(),
        })
        .await?;
    let secret = match next_message(&mut reader).await? {
        Some(ShellMessage::DesktopAuth(secret)) => secret,
        Some(ShellMessage::Shutdown) => {
            events.send(HostEvent::ShutdownComplete).await?;
            return Ok(ExitCode::SUCCESS);
        }
        _ => return Ok(ExitCode::SUCCESS),
    };

    let mut signals = signals;
    let options = boot_options(runtime_dir, project_dir)?;
    let backend_state_root = options
        .profile_directory
        .as_ref()
        .map(|directory| directory.join("desktop-backend"))
        .unwrap_or_else(|| options.home.join("desktop-backend"));
    let boot = tokio::spawn(boot_profile(options));
    let runtime = match wait_for_boot(boot, &mut reader, &events, &mut signals).await? {
        Ok(runtime) => runtime,
        Err(code) => return Ok(code),
    };
    for warning in &runtime.warnings {
        tracing::warn!("{warning}");
    }
    runtime.log_composition_diff();

    let admission = DesktopAdmission::new(secret, DESKTOP_PEER.into());
    let mut router = RpcRouter::new(Arc::new(admission));
    let gateway = match install_desktop_remote(&mut router, &backend_state_root).await {
        Ok(gateway) => gateway,
        Err(error) => {
            runtime.mark_transport_failed();
            let message = format!("dsh desktop host Remote composition failed: {error:#}");
            runtime.shutdown().await;
            events
                .send(HostEvent::Fatal {
                    message,
                    diagnostic: None,
                })
                .await?;
            return Ok(ExitCode::FAILURE);
        }
    };
    let router = router.with_gateway(gateway);
    let state = Arc::new(HostState::new(router));
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(serve_until(
        HostOptions::desktop(),
        state.clone(),
        async move {
            let _ = stopped.await;
        },
    ));
    let address = match state.lifecycle().ready().await {
        Ok(address) => {
            if let Some(webserver) =
                runtime
                    .booted
                    .runtime
                    .get::<dsh_host_webserver::units::u007c::WebServer>("webServer")
            {
                webserver.set_listened_port(address.port());
            }
            address
        }
        Err(_) => {
            runtime.mark_transport_failed();
            let message = match server.await {
                Ok(Err(error)) => format!("dsh desktop host could not listen: {error}"),
                _ => "dsh desktop host stopped before it was ready".to_owned(),
            };
            runtime.shutdown().await;
            events
                .send(HostEvent::Fatal {
                    message,
                    diagnostic: None,
                })
                .await?;
            return Ok(ExitCode::FAILURE);
        }
    };
    runtime.mark_transport_ready();
    events
        .send(HostEvent::Ready {
            url: format!("http://{address}"),
            injections: None,
        })
        .await?;

    let mut exit_events = runtime.exit_events();
    let trigger = serve_control(&mut reader, &events, &mut signals, &mut exit_events).await;
    let exit = shutdown(
        trigger,
        async {
            let _ = stop.send(());
            server
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())
        },
        async {
            signals.wait().await;
        },
        PROCESS_SHUTDOWN_TIMEOUT,
    )
    .await;
    // Plugin teardown is part of the acknowledged Host shutdown. The shell's
    // deadline therefore covers both HTTP drain and the Cordis effect stack.
    runtime.shutdown().await;
    if let Trigger::Natural(0) = trigger {
        let _ = events.send(HostEvent::ShutdownComplete).await;
    }
    crate::finish(exit)
}

/// Answer correlated shell requests until shutdown, a signal, or a closed channel.
async fn serve_control(
    reader: &mut BufReader<OwnedReadHalf>,
    events: &Events,
    signals: &mut crate::Signals,
    exit_events: &mut tokio::sync::watch::Receiver<Option<u8>>,
) -> Trigger {
    if let Some(code) = *exit_events.borrow() {
        return Trigger::Natural(code);
    }
    loop {
        let message = tokio::select! {
            code = signals.wait() => return Trigger::Signal(code),
            changed = exit_events.changed() => {
                if changed.is_ok() {
                    if let Some(code) = *exit_events.borrow() {
                        return Trigger::Natural(code);
                    }
                }
                continue;
            }
            message = next_message(reader) => message,
        };
        let reply = match message {
            Ok(Some(ShellMessage::Shutdown)) => return Trigger::Natural(0),
            // A closed channel means the shell died; the Host must not outlive it.
            Ok(None) | Err(_) => return Trigger::Natural(1),
            Ok(Some(ShellMessage::DesktopAuth(_) | ShellMessage::FileDragCancel { .. })) => {
                continue;
            }
            // No native task registry exists yet, so no work can be active.
            Ok(Some(ShellMessage::QuitInspection { request_id })) => HostEvent::QuitInspection {
                request_id,
                active_tasks: false,
                scheduled_tasks: false,
                error: None,
            },
            Ok(Some(ShellMessage::UpdateTasks { request_id, .. })) => HostEvent::UpdateTasks {
                request_id,
                active: false,
                error: None,
            },
            Ok(Some(ShellMessage::FileDragResource { request_id, .. })) => {
                HostEvent::FileDragResource {
                    request_id,
                    resource: None,
                    error: Some("File drag is not supported by the native Host yet".into()),
                }
            }
        };
        if events.send(reply).await.is_err() {
            return Trigger::Natural(1);
        }
    }
}

/// Next valid shell message; invalid frames are ignored like the oracle's
/// `isDesktopControlMessage` filter, except a malformed credential.
async fn next_message(
    reader: &mut BufReader<OwnedReadHalf>,
) -> anyhow::Result<Option<ShellMessage>> {
    let mut frame = Vec::new();
    loop {
        match control::read_frame(reader, &mut frame).await? {
            None => return Ok(None),
            Some(()) => {
                if let Some(message) = ShellMessage::decode(&frame)? {
                    return Ok(Some(message));
                }
            }
        }
    }
}
