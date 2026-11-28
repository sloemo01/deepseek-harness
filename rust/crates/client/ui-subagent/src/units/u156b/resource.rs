//! Sidebar-chat resource lifecycle and cancellation facades.

use dsh_ui_prelude::tokio::sync::watch;

use super::wire::{SessionTarget, parse_subagent_chat_address};

/// Native abort controller backing the resource provider's `AbortSignal` contract.
pub struct AbortController {
    sender: watch::Sender<bool>,
}

impl AbortController {
    pub fn new() -> Self {
        let (sender, _) = watch::channel(false);
        Self { sender }
    }

    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            receiver: self.sender.subscribe(),
        }
    }

    pub fn abort(&self) {
        self.sender.send_replace(true);
    }
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

/// Cloneable signal observation exactly sufficient for `signal.aborted` and a one-shot abort wait.
#[derive(Clone)]
pub struct AbortSignal {
    receiver: watch::Receiver<bool>,
}

impl AbortSignal {
    pub fn is_aborted(&self) -> bool {
        *self.receiver.borrow()
    }

    /// Resolve when aborted. An already-aborted signal resolves immediately.
    pub async fn wait(&self) {
        if self.is_aborted() {
            return;
        }
        let mut receiver = self.receiver.clone();
        loop {
            if receiver.changed().await.is_err() || *receiver.borrow() {
                return;
            }
        }
    }
}

/// Oracle helper names preserved for integration adapters.
pub fn is_abort_requested(signal: &AbortSignal) -> bool {
    signal.is_aborted()
}

/// Oracle helper names preserved for integration adapters.
pub async fn wait_for_abort(signal: &AbortSignal) {
    signal.wait().await;
}

/// Retention options corresponding to `{ source: 'sidebarChat', facets: { conversation: true }, signal }`.
pub struct RetainOptions<'a> {
    pub source: &'static str,
    pub conversation: bool,
    pub signal: &'a AbortSignal,
}

impl<'a> RetainOptions<'a> {
    pub fn sidebar_chat(signal: &'a AbortSignal) -> Self {
        Self {
            source: "sidebarChat",
            conversation: true,
            signal,
        }
    }
}

/// RAII form of the oracle's explicit `reference.release()`. Dropping without
/// calling `release` still releases exactly once; `release` is the explicit form.
pub struct SessionReferenceLease {
    release: Option<Box<dyn FnOnce() + 'static>>,
}

impl SessionReferenceLease {
    pub fn new(release: impl FnOnce() + 'static) -> Self {
        Self {
            release: Some(Box::new(release)),
        }
    }

    pub fn release(mut self) {
        self.release_inner();
    }

    fn release_inner(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

impl Drop for SessionReferenceLease {
    fn drop(&mut self) {
        self.release_inner();
    }
}

/// Narrow sessions service used by the `subagentchat` provider. The real
/// session-controller lane adapts its retain operation to this facade.
pub trait SidebarChatSessions {
    fn retain(&self, target: &SessionTarget, options: RetainOptions<'_>) -> SessionReferenceLease;
}

/// Value retained by one live chat resource occurrence.
pub struct SubagentChatResource {
    pub address: SessionTarget,
    pub reference: SessionReferenceLease,
}

/// Live yielded resource. Holding it keeps the Session reference retained;
/// dropping it is the generator-finally release.
pub struct SubagentChatResourceLease {
    pub resource: SubagentChatResource,
}

impl SubagentChatResourceLease {
    /// Continue the async-generator lifetime: wait for abort, then run `finally`
    /// by releasing the reference exactly once.
    pub async fn hold_until_abort(self, signal: &AbortSignal) {
        signal.wait().await;
        self.resource.reference.release();
    }
}

/// Open one `subagentchat` resource occurrence with the oracle's exact order:
/// parse/fail invalid input, return before retention when already aborted,
/// retain, yield the live value, then hold it until the caller chooses
/// [`SubagentChatResourceLease::hold_until_abort`].
pub async fn open_subagent_chat_resource<S>(
    resource_address: &str,
    sessions: &S,
    signal: &AbortSignal,
) -> Result<Option<SubagentChatResourceLease>, String>
where
    S: SidebarChatSessions + ?Sized,
{
    let Some(address) = parse_subagent_chat_address(resource_address) else {
        return Err(format!(
            "ui-subagent: invalid chat resource address \"{resource_address}\""
        ));
    };
    if is_abort_requested(signal) {
        return Ok(None);
    }
    let reference = sessions.retain(&address, RetainOptions::sidebar_chat(signal));
    Ok(Some(SubagentChatResourceLease {
        resource: SubagentChatResource { address, reference },
    }))
}

/// Static provider identity consumed by the client resources registry.
pub const SUBAGENT_CHAT_PROTOCOL: &str = "subagentchat";

/// Resource provider facade registered under `protocol: 'subagentchat'`.
///
/// The generic resources registry is another migration lane. This object owns
/// the complete address parsing/retention/abort lifecycle; integration only
/// adapts the yielded lease into that registry's stream sink.
pub struct SubagentChatResourceProvider<S> {
    sessions: S,
}

impl<S> SubagentChatResourceProvider<S> {
    pub fn new(sessions: S) -> Self {
        Self { sessions }
    }

    pub const fn protocol(&self) -> &'static str {
        SUBAGENT_CHAT_PROTOCOL
    }

    pub fn sessions(&self) -> &S {
        &self.sessions
    }
}

impl<S> SubagentChatResourceProvider<S>
where
    S: SidebarChatSessions,
{
    pub async fn open(
        &self,
        resource_address: &str,
        signal: &AbortSignal,
    ) -> Result<Option<SubagentChatResourceLease>, String> {
        open_subagent_chat_resource(resource_address, &self.sessions, signal).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u156b::wire::{SubagentChatAddress, SubagentChatMode, subagent_chat_address};
    use dsh_ui_prelude::tokio;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    struct Sessions {
        retained: Arc<AtomicUsize>,
        released: Arc<AtomicUsize>,
        targets: Mutex<Vec<SessionTarget>>,
    }

    impl SidebarChatSessions for Sessions {
        fn retain(
            &self,
            target: &SessionTarget,
            options: RetainOptions<'_>,
        ) -> SessionReferenceLease {
            assert_eq!(options.source, "sidebarChat");
            assert!(options.conversation);
            self.retained.fetch_add(1, Ordering::Relaxed);
            self.targets
                .lock()
                .expect("targets poisoned")
                .push(target.clone());
            let released = self.released.clone();
            SessionReferenceLease::new(move || {
                released.fetch_add(1, Ordering::Relaxed);
            })
        }
    }

    fn sessions() -> Sessions {
        Sessions {
            retained: Arc::new(AtomicUsize::new(0)),
            released: Arc::new(AtomicUsize::new(0)),
            targets: Mutex::new(vec![]),
        }
    }

    #[test]
    fn invalid_address_uses_exact_error() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let controller = AbortController::new();
            let result = open_subagent_chat_resource(
                "dsh-resource://other/session/a",
                &sessions(),
                &controller.signal(),
            )
            .await;
            match result {
                Err(error) => assert_eq!(
                    error,
                    "ui-subagent: invalid chat resource address \"dsh-resource://other/session/a\""
                ),
                Ok(_) => panic!("invalid address unexpectedly opened"),
            }
        });
    }

    #[test]
    fn already_aborted_open_returns_without_retaining() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let controller = AbortController::new();
            controller.abort();
            let sessions = sessions();
            let result = open_subagent_chat_resource(
                "dsh-resource://subagentchat/session/a",
                &sessions,
                &controller.signal(),
            )
            .await
            .expect("valid");
            assert!(result.is_none());
            assert_eq!(sessions.retained.load(Ordering::Relaxed), 0);
        });
    }

    #[test]
    fn abort_releases_retained_reference_once() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let controller = AbortController::new();
            let signal = controller.signal();
            let sessions = sessions();
            let retained = sessions.retained.clone();
            let released = sessions.released.clone();
            let target = SubagentChatAddress {
                parent_session_id: "p".into(),
                child_session_id: "c".into(),
                mode: SubagentChatMode::Unknown,
            };
            let address = subagent_chat_address(&target);
            let lease = open_subagent_chat_resource(&address, &sessions, &signal)
                .await
                .expect("valid")
                .expect("not aborted");
            assert_eq!(retained.load(Ordering::Relaxed), 1);
            assert_eq!(lease.resource.address, SessionTarget::Subagent(target));
            controller.abort();
            lease.hold_until_abort(&signal).await;
            assert_eq!(released.load(Ordering::Relaxed), 1);
        });
    }
}
