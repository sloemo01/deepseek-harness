mod config;
#[cfg(unix)]
mod desktop;
mod desktop_remote;
mod runtime_boot;

use crate::runtime_boot::{
    RuntimeBoot, RuntimeBootOptions, boot_profile, discover_install_directory, harness_home,
};
use dsh_bundle_web_app::units::u099c::{WEB_STARTUP_SERVICE, WebStartup};
use dsh_cordis::js_bridge::JsServiceValue;
use dsh_host::{
    HostOptions, HostState, serve_until,
    shutdown::{Exit, PROCESS_SHUTDOWN_TIMEOUT, Trigger, shutdown},
};
use std::{io, net::IpAddr, path::PathBuf, process::ExitCode, sync::Arc};
use tokio::sync::oneshot;

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    match config::parse(std::env::args().skip(1))? {
        config::Command::Help => {
            println!("{}", config::USAGE);
            Ok(ExitCode::SUCCESS)
        }
        config::Command::Serve {
            profile,
            args,
            overlays,
        } => serve_web(profile, args, overlays).await,
        config::Command::DesktopHost {
            runtime_dir,
            project_dir,
        } => {
            init_tracing();
            #[cfg(unix)]
            return desktop::run(Signals::install()?, runtime_dir, project_dir).await;
            #[cfg(not(unix))]
            anyhow::bail!("desktop-host is not supported on this platform");
        }
    }
}

async fn settle_interrupted_boot(
    boot: tokio::task::JoinHandle<anyhow::Result<RuntimeBoot>>,
    code: u8,
) -> anyhow::Result<ExitCode> {
    // Startup owns partially mounted effects even when a signal arrives before
    // activation settles. Let activation finish, then unwind its real stack.
    match boot.await {
        Ok(Ok(runtime)) => runtime.shutdown().await,
        Ok(Err(error)) => return Err(error),
        Err(error) => return Err(anyhow::anyhow!("profile boot task failed to join: {error}")),
    }
    Ok(ExitCode::from(code))
}

fn web_host_options(startup: Option<WebStartup>) -> anyhow::Result<HostOptions> {
    let mut options = HostOptions::default();
    let Some(startup) = startup else {
        return Ok(options);
    };
    anyhow::ensure!(
        startup.tls.is_none(),
        "web TLS listeners are not implemented by the Rust Host yet"
    );
    anyhow::ensure!(
        startup.public_url.is_none() && startup.trusted_hosts.is_empty(),
        "public-url and trusted-host admission are not implemented by the Rust Host yet"
    );
    if let Some(host) = startup.host {
        let ip = host.parse::<IpAddr>().map_err(|_| {
            anyhow::anyhow!("web host names are not implemented by the Rust Host yet: {host:?}")
        })?;
        options.bind.set_ip(ip);
    }
    if let Some(port) = startup.port {
        options.bind.set_port(
            u16::try_from(port)
                .map_err(|_| anyhow::anyhow!("--port must be between 0 and 65535, got {port}"))?,
        );
    }
    Ok(options)
}

async fn serve_web(
    profile: String,
    args: Vec<String>,
    overlays: Vec<PathBuf>,
) -> anyhow::Result<ExitCode> {
    init_tracing();
    let mut signals = Signals::install()?;
    let home = harness_home(None)?;
    let install_directory = discover_install_directory();
    let cwd = std::env::current_dir()?;
    let boot = tokio::spawn(boot_profile(RuntimeBootOptions {
        args,
        cwd,
        home,
        install_directory,
        overlays,
        required_entries: None,
        profile_directory: None,
        profile_name: profile,
    }));
    let mut boot = boot;
    let runtime = tokio::select! {
        joined = &mut boot => joined.map_err(|error| anyhow::anyhow!("profile boot task failed to join: {error}"))??,
        code = signals.wait() => return settle_interrupted_boot(boot, code).await,
    };
    for warning in &runtime.warnings {
        tracing::warn!("{warning}");
    }
    runtime.log_composition_diff();
    let mut exit_events = runtime.exit_events();
    if let Some(code) = *exit_events.borrow() {
        runtime.shutdown().await;
        return Ok(ExitCode::from(code));
    }
    let startup = runtime
        .booted
        .runtime
        .get::<JsServiceValue>(WEB_STARTUP_SERVICE)
        .map(|stored| serde_json::from_value::<WebStartup>(stored.0.clone()))
        .transpose()?;
    let options = web_host_options(startup)?;

    let (stop, stopped) = oneshot::channel::<()>();
    let state = Arc::new(HostState::default());
    let lifecycle = state.lifecycle().subscribe();
    let mut server = tokio::spawn(serve_until(options, state, async move {
        let _ = stopped.await;
    }));
    if dsh_host::lifecycle::wait_ready(lifecycle).await.is_err() {
        runtime.mark_transport_failed();
        runtime.shutdown().await;
        return match server.await {
            Ok(Err(error)) => Err(anyhow::anyhow!("dsh web host could not listen: {error}")),
            Ok(Ok(())) => Err(anyhow::anyhow!("dsh web host stopped before it was ready")),
            Err(error) => Err(anyhow::anyhow!("dsh web host task failed to join: {error}")),
        };
    }
    runtime.mark_transport_ready();
    let trigger = loop {
        if let Some(code) = *exit_events.borrow() {
            break Trigger::Natural(code);
        }
        tokio::select! {
            code = signals.wait() => break Trigger::Signal(code),
            changed = exit_events.changed() => {
                if changed.is_err() {
                    break Trigger::Natural(1);
                }
            }
            result = &mut server => {
                result??;
                runtime.shutdown().await;
                return Ok(ExitCode::SUCCESS);
            }
        }
    };
    let exit = shutdown(
        trigger,
        async {
            let _ = stop.send(());
            let drained = server
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string());
            runtime.shutdown().await;
            drained
        },
        async {
            signals.wait().await;
        },
        PROCESS_SHUTDOWN_TIMEOUT,
    )
    .await;
    finish(exit)
}

fn init_tracing() {
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
}

/// A forced exit must not wait for live handles in the runtime.
fn finish(exit: Exit) -> anyhow::Result<ExitCode> {
    match exit {
        Exit::Complete(code) => Ok(ExitCode::from(code)),
        Exit::Force(code) => std::process::exit(code.into()),
    }
}

/// Profile shutdown uses 0 for SIGTERM and 130 for SIGINT, after cleanup.
/// See `apps/cli/src/profile-boot.ts`.
struct Signals {
    #[cfg(unix)]
    interrupt: tokio::signal::unix::Signal,
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
}

impl Signals {
    fn install() -> io::Result<Self> {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            Ok(Self {
                interrupt: signal(SignalKind::interrupt())?,
                terminate: signal(SignalKind::terminate())?,
            })
        }
        #[cfg(not(unix))]
        Ok(Self {})
    }

    async fn wait(&mut self) -> u8 {
        #[cfg(unix)]
        {
            let Self {
                interrupt,
                terminate,
            } = self;
            tokio::select! {
                _ = interrupt.recv() => 130,
                _ = terminate.recv() => 0,
            }
        }
        #[cfg(not(unix))]
        {
            if let Err(error) = tokio::signal::ctrl_c().await {
                tracing::error!(%error, "could not receive a shutdown signal");
                return 1;
            }
            130
        }
    }
}
