use dsh_host::{HostOptions, HostState, serve};
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let mut options = HostOptions::default();
    let args: Vec<String> = std::env::args().collect();
    if let Some(index) = args.iter().position(|arg| arg == "--port") {
        if let Some(port) = args
            .get(index + 1)
            .and_then(|value| value.parse::<u16>().ok())
        {
            options.bind.set_port(port);
        }
    }

    let state = Arc::new(HostState::default());
    state
        .booted
        .store(true, std::sync::atomic::Ordering::SeqCst);
    tracing::info!(%options.bind, "starting Rust dsh host scaffold");
    serve(options, state).await?;
    Ok(())
}
