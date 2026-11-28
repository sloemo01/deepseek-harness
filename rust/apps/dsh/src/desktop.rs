//! `dsh desktop-host`: the Host child supervised by the native desktop shell.
//! Oracle: `apps/desktop-host/src/index.ts` and its `authentication.ts`.
//!
//! The production protocol stays external: the shell reaches this Host only
//! over its owned loopback HTTP listener, authenticated by the private
//! credential received on the inherited control socket.

use dsh_host::{
    HostOptions, HostState,
    authentication::DesktopAdmission,
    control::{self, HostEvent, ShellMessage},
    rpc::RpcRouter,
    serve_until,
    shutdown::{PROCESS_SHUTDOWN_TIMEOUT, Trigger, shutdown},
};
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

pub async fn run(signals: crate::Signals) -> anyhow::Result<ExitCode> {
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
    let admission = DesktopAdmission::new(secret, DESKTOP_PEER.into());
    let state = Arc::new(HostState::new(RpcRouter::new(Arc::new(admission))));
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(serve_until(
        HostOptions::desktop(),
        state.clone(),
        async move {
            let _ = stopped.await;
        },
    ));
    let address = match state.lifecycle().ready().await {
        Ok(address) => address,
        Err(_) => {
            let message = match server.await {
                Ok(Err(error)) => format!("dsh desktop host could not listen: {error}"),
                _ => "dsh desktop host stopped before it was ready".to_owned(),
            };
            events
                .send(HostEvent::Fatal {
                    message,
                    diagnostic: None,
                })
                .await?;
            return Ok(ExitCode::FAILURE);
        }
    };
    events
        .send(HostEvent::Ready {
            url: format!("http://{address}"),
            injections: None,
        })
        .await?;

    let mut signals = signals;
    let trigger = serve_control(&mut reader, &events, &mut signals).await;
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
) -> Trigger {
    loop {
        let message = tokio::select! {
            code = signals.wait() => return Trigger::Signal(code),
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
