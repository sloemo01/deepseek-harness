mod config;
#[cfg(unix)]
mod desktop;
mod runtime_boot;

use dsh_host::{
    HostState, serve_until,
    shutdown::{Exit, PROCESS_SHUTDOWN_TIMEOUT, Trigger, shutdown},
};
use std::{io, process::ExitCode, sync::Arc};
use tokio::sync::oneshot;

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    let args = config::parse(std::env::args().skip(1))?;
    let options = match args {
        config::Command::Help => {
            println!("{}", config::USAGE);
            return Ok(ExitCode::SUCCESS);
        }
        config::Command::Serve(options) => options,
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
    };
    init_tracing();

    let mut signals = Signals::install()?;
    let (stop, stopped) = oneshot::channel::<()>();
    let mut server = tokio::spawn(serve_until(
        options,
        Arc::new(HostState::default()),
        async move {
            let _ = stopped.await;
        },
    ));
    let code = tokio::select! {
        code = signals.wait() => code,
        result = &mut server => {
            result??;
            return Ok(ExitCode::SUCCESS);
        }
    };
    let exit = shutdown(
        Trigger::Signal(code),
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
