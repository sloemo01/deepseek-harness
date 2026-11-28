//! Launcher-owned argv, bounded exit requests, and stdio readiness.

use dsh_cordis::{Context, Plugin};
use dsh_prelude::{
    anyhow::{Result, anyhow},
    async_trait,
    tokio::{self, sync::watch},
};
use std::{future::Future, sync::Arc};

pub struct CmdlineArgs(pub Vec<String>);
pub struct AppExit(pub Arc<dyn Fn(u8) + Send + Sync>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Startup {
    #[default]
    Pending,
    Ready,
    Failed,
}

#[derive(Clone)]
pub struct AppReady(watch::Sender<Startup>);

impl Default for AppReady {
    fn default() -> Self {
        Self(watch::Sender::new(Startup::Pending))
    }
}

impl AppReady {
    /// Called by the launcher once activation has succeeded or definitively failed.
    pub fn settle(&self, ready: bool) {
        self.0.send_if_modified(|state| {
            if *state != Startup::Pending {
                return false;
            }
            *state = if ready {
                Startup::Ready
            } else {
                Startup::Failed
            };
            true
        });
    }

    pub async fn ready(&self) -> bool {
        let mut receiver = self.0.subscribe();
        receiver
            .wait_for(|state| *state != Startup::Pending)
            .await
            .is_ok_and(|state| *state == Startup::Ready)
    }
}

pub struct Launcher {
    pub args: Vec<String>,
    pub exit: Arc<AppExit>,
    pub ready: Option<Arc<AppReady>>,
}

#[async_trait]
impl Plugin for Launcher {
    fn name(&self) -> &'static str {
        "launcher-cmdline"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        ctx.provide("cmdlineArgs", Arc::new(CmdlineArgs(self.args.clone())))?;
        ctx.provide("appExit", self.exit.clone())?;
        if let Some(ready) = &self.ready {
            ctx.provide("appReady", ready.clone())?;
        }
        Ok(())
    }
}

/// Observe the transport's EOF notification without consuming its stdin.
/// Protect startup failure from a successful exit requested by an early EOF.
pub fn exit_on_stdin_end(
    ctx: &Context,
    eof: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let services = ctx
        .get::<AppExit>("appExit")
        .zip(ctx.get::<AppReady>("appReady"));
    let (exit, ready) = services.ok_or_else(|| {
        anyhow!("stdio app: the launcher must provide appExit and appReady before the tree mounts")
    })?;
    let cancellation = ctx.cancellation();
    let listener = tokio::spawn(async move {
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => {}
            should_exit = async { eof.await; ready.ready().await } => {
                if should_exit && !cancellation.is_cancelled() { exit.0(0); }
            }
        }
    });
    let abort = listener.abort_handle();
    if let Err(error) = ctx.effect(move || async move {
        listener.abort();
        let _ = listener.await;
    }) {
        abort.abort();
        return Err(error.into());
    }
    Ok(())
}

pub enum Parse<T> {
    Run(T),
    Exit {
        code: u8,
        stdout: String,
        stderr: String,
    },
}

/// Run the app-owned grammar and publish a successful parse at the call site.
pub fn parse<T>(
    ctx: &Context,
    name: &str,
    parser: impl FnOnce(&[String]) -> Result<Parse<T>>,
    mut write: impl FnMut(&str, &str) -> Result<()>,
) -> Result<Option<T>> {
    let args = ctx
        .get::<CmdlineArgs>("cmdlineArgs")
        .zip(ctx.get::<AppExit>("appExit"));
    let (args, exit) = args.ok_or_else(|| {
        anyhow!("{name}: the launcher must provide cmdlineArgs and appExit before the tree mounts")
    })?;
    match parser(&args.0)? {
        Parse::Run(parsed) => Ok(Some(parsed)),
        Parse::Exit {
            code,
            stdout,
            stderr,
        } => {
            write(&stdout, &stderr)?;
            exit.0(code);
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_cordis::Runtime;
    use std::sync::Mutex;
    use tokio::{sync::oneshot, time::timeout};

    struct Stdio {
        eof: Mutex<Option<oneshot::Receiver<()>>>,
    }

    #[async_trait]
    impl Plugin for Stdio {
        fn name(&self) -> &'static str {
            "test-stdio"
        }

        async fn apply(&self, ctx: &Context) -> Result<()> {
            let eof = self.eof.lock().unwrap().take().unwrap();
            exit_on_stdin_end(ctx, async {
                let _ = eof.await;
            })
        }
    }

    #[tokio::test]
    async fn buffered_transport_eof_requests_exit_only_after_successful_startup() {
        for startup_succeeds in [false, true] {
            let (send_eof, eof) = oneshot::channel();
            let (exited, mut exits) = watch::channel(None);
            let ready = Arc::new(AppReady::default());
            let mut app = Runtime::new();
            app.mount(&Launcher {
                args: vec!["--resume".into(), "an id".into()],
                exit: Arc::new(AppExit(Arc::new(move |code| {
                    exited.send_replace(Some(code));
                }))),
                ready: Some(ready.clone()),
            })
            .await
            .unwrap();
            assert_eq!(
                app.get::<CmdlineArgs>("cmdlineArgs").unwrap().0,
                ["--resume", "an id"]
            );
            send_eof.send(()).unwrap();
            app.mount(&Stdio {
                eof: Mutex::new(Some(eof)),
            })
            .await
            .unwrap();
            assert_eq!(*exits.borrow(), None);
            ready.settle(startup_succeeds);
            if startup_succeeds {
                assert_eq!(
                    *timeout(
                        std::time::Duration::from_secs(5),
                        exits.wait_for(Option::is_some)
                    )
                    .await
                    .unwrap()
                    .unwrap(),
                    Some(0)
                );
            }
            app.shutdown().await;
            assert_eq!(*exits.borrow(), startup_succeeds.then_some(0));
        }
    }
}
