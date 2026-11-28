//! In-memory login link and clipboard outcomes, independent of the QR invitation.

use std::sync::{
    Arc, Mutex as StdMutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use dsh_client_store::units::u139b::{FlushMode, ObservableSnapshot, SnapshotStore};
use dsh_prelude::tokio::sync::Mutex as AsyncMutex;

use super::remote::{ClipboardWriter, LoginLinkRemote};
use super::types::{LoginLinkNotice, LoginLinkPhase, LoginLinkState, RemoteOutcome};

type DynamicStringQuery = Arc<dyn Fn() -> Option<String> + Send + Sync>;
type DynamicFlag = Arc<dyn Fn() -> bool + Send + Sync>;

/// Owns credential reads and clipboard writes; disposal drains them and discards late results.
///
/// Rust futures do not have JavaScript promise identity, so overlapping callers serialize on
/// operation-local mutexes rather than receiving the same promise object. The externally visible
/// single-read/single-write, retry, warning-generation, and late-result semantics are unchanged.
pub struct LoginLinkController {
    /// In-memory credential and feedback, cleared when the plugin unloads.
    pub store: Arc<SnapshotStore<LoginLinkState>>,
    remote: Arc<dyn LoginLinkRemote>,
    write: Arc<dyn ClipboardWriter>,
    access_address: DynamicStringQuery,
    can_copy_credential: DynamicFlag,
    live: AtomicBool,
    load_lock: AsyncMutex<()>,
    copy_lock: AsyncMutex<()>,
    read_generation: AtomicU64,
    warning_generation: AtomicU64,
    inflight: AtomicU64,
    drain: dsh_prelude::tokio::sync::Notify,
    _private: StdMutex<()>,
}

impl LoginLinkController {
    pub fn new(
        remote: Arc<dyn LoginLinkRemote>,
        write: Arc<dyn ClipboardWriter>,
        access_address: DynamicStringQuery,
        can_copy_credential: DynamicFlag,
    ) -> Self {
        Self {
            store: Arc::new(SnapshotStore::new(
                LoginLinkState::default(),
                FlushMode::Sync,
                None,
            )),
            remote,
            write,
            access_address,
            can_copy_credential,
            live: AtomicBool::new(true),
            load_lock: AsyncMutex::new(()),
            copy_lock: AsyncMutex::new(()),
            read_generation: AtomicU64::new(0),
            warning_generation: AtomicU64::new(0),
            inflight: AtomicU64::new(0),
            drain: dsh_prelude::tokio::sync::Notify::new(),
            _private: StdMutex::new(()),
        }
    }

    /// Retire the specified clipboard notice.
    pub fn dismiss_copy_notice(&self, sequence: u64) {
        if self.store.get_snapshot().sequence == sequence {
            self.store.update(|state| state.notice = None);
        }
    }

    /// Read the login link before a copy gesture so clipboard fallback keeps user activation.
    pub async fn load(&self) {
        if !self.live.load(Ordering::SeqCst) || !(self.can_copy_credential)() {
            return;
        }
        // A refresh requested during a clipboard write starts only after that write settles.
        drop(self.copy_lock.lock().await);
        let _load = self.load_lock.lock().await;
        if !self.live.load(Ordering::SeqCst) || !(self.can_copy_credential)() {
            return;
        }
        self.inflight.fetch_add(1, Ordering::SeqCst);
        let previous_url = self.store.get_snapshot().url;
        self.store.update(|state| {
            state.phase = LoginLinkPhase::Loading;
            state.url = None;
            state.notice = None;
        });
        let generation = self.read_generation.load(Ordering::SeqCst);
        match self.remote.login_url().await {
            Ok(RemoteOutcome::Ok { value }) => {
                if self.live.load(Ordering::SeqCst)
                    && self.read_generation.load(Ordering::SeqCst) == generation
                {
                    let copying = self.copy_in_progress().await;
                    self.store.update(|state| {
                        state.url = Some(value.clone());
                        state.phase = if copying {
                            LoginLinkPhase::Copying
                        } else {
                            LoginLinkPhase::Ready
                        };
                        if state.url != previous_url {
                            state.copied = false;
                        }
                    });
                }
            }
            Ok(RemoteOutcome::Err { .. }) | Err(_) => {
                if self.live.load(Ordering::SeqCst)
                    && self.read_generation.load(Ordering::SeqCst) == generation
                {
                    let copying = self.copy_in_progress().await;
                    self.store.update(|state| {
                        state.phase = if copying {
                            LoginLinkPhase::Copying
                        } else {
                            LoginLinkPhase::Error
                        };
                        state.copied = false;
                    });
                }
            }
        }
        self.inflight.fetch_sub(1, Ordering::SeqCst);
        self.drain.notify_waiters();
    }

    async fn copy_in_progress(&self) -> bool {
        // `try_lock` succeeds only when no write owns the mutex. Immediately drop the guard.
        self.copy_lock.try_lock().is_err()
    }

    /// Discard the previous deployment's credential and its outstanding read.
    pub fn invalidate(&self) {
        self.read_generation.fetch_add(1, Ordering::SeqCst);
        self.warning_generation.fetch_add(1, Ordering::SeqCst);
        let copying = self.copy_lock.try_lock().is_err();
        self.store.update(|state| {
            state.url = None;
            state.copied = false;
            state.notice = None;
            state.phase = if copying {
                LoginLinkPhase::Copying
            } else {
                LoginLinkPhase::Ready
            };
        });
    }

    /// Clear the page's credential warning without discarding clipboard outcomes or the cached URL.
    pub fn reset_copy_warning(&self) {
        self.warning_generation.fetch_add(1, Ordering::SeqCst);
        self.store.update(|state| state.copied = false);
    }

    /// Copy the cached credential or current clean address directly from the user's gesture.
    pub async fn copy(&self) {
        if !self.live.load(Ordering::SeqCst) {
            return;
        }
        let _copy = self.copy_lock.lock().await;
        if !self.live.load(Ordering::SeqCst) {
            return;
        }
        self.inflight.fetch_add(1, Ordering::SeqCst);
        let credential_url = if (self.can_copy_credential)() {
            self.store.get_snapshot().url
        } else {
            None
        };
        let url = credential_url.clone().or_else(|| (self.access_address)());
        let Some(url) = url else {
            self.inflight.fetch_sub(1, Ordering::SeqCst);
            self.drain.notify_waiters();
            return;
        };
        let warning_generation = self.warning_generation.load(Ordering::SeqCst);
        self.store.update(|state| {
            state.phase = LoginLinkPhase::Copying;
            state.notice = None;
        });
        let copied = match self.write.write(&url).await {
            Ok(copied) => copied,
            Err(_) => false,
        };
        if self.live.load(Ordering::SeqCst) {
            self.store.update(|state| {
                state.phase = LoginLinkPhase::Ready;
                state.copied |= copied
                    && credential_url.is_some()
                    && state.url.as_deref() == Some(url.as_str())
                    && self.warning_generation.load(Ordering::SeqCst) == warning_generation;
                state.notice = Some(if copied {
                    LoginLinkNotice::LinkCopied
                } else {
                    LoginLinkNotice::CopyFailed
                });
                state.sequence += 1;
            });
        }
        self.inflight.fetch_sub(1, Ordering::SeqCst);
        self.drain.notify_waiters();
    }

    /// Discard the credential, stop new work, and ignore late results after owned work settles.
    pub async fn dispose(&self) {
        self.live.store(false, Ordering::SeqCst);
        self.read_generation.fetch_add(1, Ordering::SeqCst);
        self.store.update(|state| {
            state.url = None;
            state.notice = None;
            state.copied = false;
        });
        while self.inflight.load(Ordering::SeqCst) != 0 {
            self.drain.notified().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::async_trait;
    use std::sync::Mutex;

    struct Remote {
        url: &'static str,
        calls: Mutex<usize>,
    }

    #[async_trait]
    impl LoginLinkRemote for Remote {
        async fn login_url(&self) -> Result<RemoteOutcome<String>, anyhow::Error> {
            *self.calls.lock().unwrap() += 1;
            Ok(RemoteOutcome::ok(self.url.to_owned()))
        }
    }

    struct Clipboard {
        values: Mutex<Vec<String>>,
        result: bool,
    }

    #[async_trait]
    impl ClipboardWriter for Clipboard {
        async fn write(&self, text: &str) -> Result<bool, anyhow::Error> {
            self.values.lock().unwrap().push(text.to_owned());
            Ok(self.result)
        }
    }

    fn setup(clipboard_result: bool) -> (LoginLinkController, Arc<Clipboard>) {
        let clipboard = Arc::new(Clipboard {
            values: Mutex::new(Vec::new()),
            result: clipboard_result,
        });
        let controller = LoginLinkController::new(
            Arc::new(Remote {
                url: "https://host.example/?token=secret",
                calls: Mutex::new(0),
            }),
            clipboard.clone(),
            Arc::new(|| Some("https://host.example/".into())),
            Arc::new(|| true),
        );
        (controller, clipboard)
    }

    #[dsh_prelude::tokio::test]
    async fn loads_and_copies_credential_with_warning() {
        let (controller, clipboard) = setup(true);
        controller.load().await;
        assert_eq!(
            controller.store.get_snapshot().url.as_deref(),
            Some("https://host.example/?token=secret")
        );
        controller.copy().await;
        assert_eq!(
            clipboard.values.lock().unwrap().as_slice(),
            ["https://host.example/?token=secret"]
        );
        let state = controller.store.get_snapshot();
        assert!(state.copied);
        assert_eq!(state.notice, Some(LoginLinkNotice::LinkCopied));
        assert_eq!(state.sequence, 1);
    }

    #[dsh_prelude::tokio::test]
    async fn failed_copy_is_retryable_and_noticed() {
        let (controller, _) = setup(false);
        controller.load().await;
        controller.copy().await;
        let state = controller.store.get_snapshot();
        assert!(!state.copied);
        assert_eq!(state.notice, Some(LoginLinkNotice::CopyFailed));
        controller.dismiss_copy_notice(state.sequence);
        assert_eq!(controller.store.get_snapshot().notice, None);
    }

    #[dsh_prelude::tokio::test]
    async fn reset_warning_keeps_url_and_notice() {
        let (controller, _) = setup(true);
        controller.load().await;
        controller.copy().await;
        controller.reset_copy_warning();
        let state = controller.store.get_snapshot();
        assert!(!state.copied);
        assert_eq!(state.notice, Some(LoginLinkNotice::LinkCopied));
        assert!(state.url.is_some());
    }
}
