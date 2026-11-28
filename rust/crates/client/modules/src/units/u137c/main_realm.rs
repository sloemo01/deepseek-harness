//! Initial execution environment supplied by the module system's startup carrier.

use std::sync::{Arc, Mutex};

use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::tokio::sync::Notify;

pub type LoadBundleHook =
    Arc<dyn Fn(String) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptRequest {
    pub url: String,
}

struct RealmState {
    pending: usize,
    closed: bool,
}

struct Inner {
    load_bundle: LoadBundleHook,
    state: Mutex<RealmState>,
    completed: Notify,
}

/// Owns execution requests without assuming the carrier has a browser document.
pub struct MainScriptRealm {
    inner: Arc<Inner>,
}

impl MainScriptRealm {
    pub const ID: &'static str = "main";

    pub fn new(load_bundle: Option<LoadBundleHook>) -> Self {
        let load_bundle = load_bundle.unwrap_or_else(|| {
            Arc::new(|url| {
                Box::pin(async move {
                    Err(format!(
                        "client-modules: no Main Realm bundle transport is available for {url}"
                    ))
                })
            })
        });
        Self {
            inner: Arc::new(Inner {
                load_bundle,
                state: Mutex::new(RealmState {
                    pending: 0,
                    closed: false,
                }),
                completed: Notify::new(),
            }),
        }
    }

    pub fn id(&self) -> &'static str {
        Self::ID
    }

    /// Submit one carrier execution. The operation is spawned so dropping the
    /// caller's future cannot cancel work already accepted by the carrier.
    pub fn execute(&self, script: ScriptRequest) -> BoxFuture<'static, Result<(), String>> {
        {
            let mut state = self.inner.state.lock().expect("main realm poisoned");
            if state.closed {
                return Box::pin(async {
                    Err("client-modules: Main Realm is disposed".to_owned())
                });
            }
            state.pending += 1;
        }
        let operation = (self.inner.load_bundle)(script.url);
        let inner = Arc::clone(&self.inner);
        let (tx, rx) = dsh_prelude::tokio::sync::oneshot::channel::<Result<(), String>>();
        dsh_prelude::tokio::spawn(async move {
            let result = operation.await;
            {
                let mut state = inner.state.lock().expect("main realm poisoned");
                state.pending = state.pending.saturating_sub(1);
            }
            inner.completed.notify_one();
            let _ = tx.send(result);
        });
        Box::pin(async move {
            rx.await.unwrap_or_else(|_| {
                Err("client-modules: Main Realm carrier operation terminated".to_owned())
            })
        })
    }

    /// Stop accepting requests and await existing carrier operations without cancelling them.
    pub async fn dispose(&self) {
        {
            let mut state = self.inner.state.lock().expect("main realm poisoned");
            state.closed = true;
            if state.pending == 0 {
                return;
            }
        }
        loop {
            if self
                .inner
                .state
                .lock()
                .expect("main realm poisoned")
                .pending
                == 0
            {
                return;
            }
            self.inner.completed.notified().await;
        }
    }
}
