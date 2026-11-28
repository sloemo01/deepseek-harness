mod config;

use dsh_host::{HostState, serve_until};
use std::{io, process::ExitCode, sync::Arc};
use tokio::sync::oneshot;

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    let args = config::parse(std::env::args().skip(1))?;
    let config::Command::Serve(options) = args else {
        println!("{}", config::USAGE);
        return Ok(ExitCode::SUCCESS);
    };
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let signals = Signals::install()?;
    let (code, interrupted) = oneshot::channel();
    serve_until(options, Arc::new(HostState::default()), async move {
        let _ = code.send(signals.wait().await);
    })
    .await?;
    Ok(ExitCode::from(interrupted.await.unwrap_or(0)))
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

    async fn wait(self) -> u8 {
        #[cfg(unix)]
        {
            let Self {
                mut interrupt,
                mut terminate,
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
