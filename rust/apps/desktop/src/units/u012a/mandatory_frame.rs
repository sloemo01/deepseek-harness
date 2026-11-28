//! Embedded mandatory-update frame bridge (`renderer/mandatory-update-frame.js`).
//!
//! The Electron oracle is a tiny, security-sensitive message-port adapter.  The
//! native shell does not use DOM frames, but it keeps the same contract here:
//! one trusted parent connection, monotonically increasing request ids, exactly
//! one completion per request, state broadcast to subscribers, and no implicit
//! action authorization.

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;

use dsh_prelude::futures;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::sync::{oneshot, watch};

/// Origin required by the embedded shell frame oracle.
pub const MANDATORY_FRAME_ORIGIN: &str = "dsh-app://app";
/// Message discriminator of the parent-to-frame connection handshake.
pub const MANDATORY_CONNECT_MESSAGE: &str = "dsh-mandatory-connect";
/// Message discriminator of parent-to-frame state publication.
pub const MANDATORY_STATE_MESSAGE: &str = "dsh-mandatory-state";
/// Message discriminator of frame-to-parent action requests.
pub const MANDATORY_ACTION_MESSAGE: &str = "dsh-mandatory-action";
/// Message discriminator of parent-to-frame action completions.
pub const MANDATORY_RESULT_MESSAGE: &str = "dsh-mandatory-result";

/// Actions exposed by the narrow mandatory-update API. Downloading,
/// installation, deferral, and navigation remain owned by the shell.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum MandatoryUpdateAction {
    Refresh,
    Download,
    Install,
    Later,
    Page,
    Copy,
}

impl MandatoryUpdateAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Refresh => "refresh",
            Self::Download => "download",
            Self::Install => "install",
            Self::Later => "later",
            Self::Page => "page",
            Self::Copy => "copy",
        }
    }
}

/// One typed native equivalent of a `dsh-mandatory-action` post.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MandatoryActionRequest {
    pub id: u64,
    pub action: MandatoryUpdateAction,
    pub version: Option<String>,
    pub confirmation_revision: Option<u64>,
}

/// Receiving end of one action request. `Ok(())` is the main-owned action
/// completing; `Err` is the oracle's "Update action failed" rejection.
pub type MandatoryActionResult = oneshot::Receiver<Result<(), MandatoryActionError>>;

/// The only error exposed to the frame for a completed-but-failed action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MandatoryActionError;

impl std::fmt::Display for MandatoryActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Update action failed")
    }
}

impl std::error::Error for MandatoryActionError {}

/// Why an action could not be posted at all.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MandatoryActionPostError {
    NotConnected,
}

impl std::fmt::Display for MandatoryActionPostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConnected => f.write_str("mandatory update frame is not connected"),
        }
    }
}

impl std::error::Error for MandatoryActionPostError {}

/// Native endpoint used by the owning shell. Implementations forward the typed
/// request to the policy owner; tests can record it in memory.
pub trait MandatoryFramePort {
    fn post_action(&mut self, request: MandatoryActionRequest);
    fn close(&mut self) {}
}

/// Proof fields checked by the DOM oracle before accepting its single port.
/// Native callers normally use [`MandatoryConnectProof::trusted_parent`], but
/// keeping the proof explicit preserves the security decision at this boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MandatoryConnectProof {
    pub trusted: bool,
    pub source_is_parent: bool,
    pub origin: String,
    pub message_type: String,
    pub port_count: usize,
}

impl MandatoryConnectProof {
    pub fn trusted_parent() -> Self {
        Self {
            trusted: true,
            source_is_parent: true,
            origin: MANDATORY_FRAME_ORIGIN.into(),
            message_type: MANDATORY_CONNECT_MESSAGE.into(),
            port_count: 1,
        }
    }

    fn accepts(&self) -> bool {
        self.trusted
            && self.source_is_parent
            && self.origin == MANDATORY_FRAME_ORIGIN
            && self.message_type == MANDATORY_CONNECT_MESSAGE
            && self.port_count == 1
    }
}

type Listener = Rc<dyn Fn(&Value)>;

struct Shared {
    state_tx: watch::Sender<Option<Value>>,
    listeners: HashMap<u64, Listener>,
    next_listener: u64,
    sequence: u64,
    pending: HashMap<u64, oneshot::Sender<Result<(), MandatoryActionError>>>,
    port: Option<Box<dyn MandatoryFramePort>>,
    closed: bool,
}

/// Single-page mandatory-update bridge. Clone it to pass the narrow API into a
/// native view; all clones share the same underlying frame, just like the one
/// `window.dshMandatoryUpdate` object in the browser oracle.
pub struct MandatoryUpdateFrame {
    inner: Rc<RefCell<Shared>>,
}

impl Clone for MandatoryUpdateFrame {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl Default for MandatoryUpdateFrame {
    fn default() -> Self {
        Self::new()
    }
}

impl MandatoryUpdateFrame {
    pub fn new() -> Self {
        let (state_tx, _) = watch::channel(None);
        Self {
            inner: Rc::new(RefCell::new(Shared {
                state_tx,
                listeners: HashMap::new(),
                next_listener: 0,
                sequence: 0,
                pending: HashMap::new(),
                port: None,
                closed: false,
            })),
        }
    }

    /// Accept the first valid trusted parent connection. Invalid handshakes and
    /// every later handshake are ignored, matching the oracle's `|| port` guard.
    pub fn connect(
        &self,
        proof: &MandatoryConnectProof,
        port: Box<dyn MandatoryFramePort>,
    ) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner.closed || inner.port.is_some() || !proof.accepts() {
            return false;
        }
        inner.port = Some(port);
        true
    }

    /// Receive one parent-owned state publication. Subscribers observe exactly
    /// the published snapshot, in publication order.
    pub fn receive_state(&self, state: Value) {
        {
            let inner = self.inner.borrow_mut();
            if inner.closed || inner.port.is_none() {
                return;
            }
            inner.state_tx.send_replace(Some(state.clone()));
        }
        // JavaScript `Set` iteration is live and insertion-ordered: listeners
        // added during publication can be reached, while listeners removed
        // before their turn cannot. Listener ids are monotonic, so scanning the
        // next still-registered id reproduces that ordering without holding a
        // borrow across user callbacks.
        let mut cursor = 1;
        loop {
            let next = {
                let inner = self.inner.borrow();
                inner
                    .listeners
                    .iter()
                    .filter(|(id, _)| **id >= cursor)
                    .min_by_key(|(id, _)| *id)
                    .map(|(id, listener)| (*id, listener.clone()))
            };
            let Some((id, listener)) = next else {
                break;
            };
            cursor = id + 1;
            let still_registered = self
                .inner
                .borrow()
                .listeners
                .get(&id)
                .is_some_and(|registered| Rc::ptr_eq(registered, &listener));
            if still_registered {
                listener(&state);
            }
        }
    }

    /// Complete one posted action. Unknown and duplicate ids are ignored.
    pub fn receive_result(&self, id: u64, ok: bool) {
        let sender = self.inner.borrow_mut().pending.remove(&id);
        if let Some(sender) = sender {
            let result = if ok {
                Ok(())
            } else {
                Err(MandatoryActionError)
            };
            let _ = sender.send(result);
        }
    }

    /// Current published state, if the initial publication has arrived.
    pub fn state(&self) -> Option<Value> {
        self.inner.borrow().state_tx.borrow().clone()
    }

    /// The oracle's `status()`: resolve the current state immediately when one
    /// exists, otherwise wait for the first parent publication. Closing the
    /// frame before that publication intentionally leaves the future pending.
    pub fn status(&self) -> impl Future<Output = Value> + 'static {
        let mut receiver = self.inner.borrow().state_tx.subscribe();
        async move {
            if let Some(state) = receiver.borrow().clone() {
                return state;
            }
            match receiver.wait_for(|state| state.is_some()).await {
                Ok(state) => state
                    .as_ref()
                    .expect("watch predicate selected a missing mandatory-update state")
                    .clone(),
                Err(_) => futures::future::pending().await,
            }
        }
    }

    /// Subscribe to state publications. The returned closure removes exactly
    /// this registration, as in the DOM API.
    pub fn subscribe(&self, listener: impl Fn(&Value) + 'static) -> impl FnOnce() + 'static {
        let id = {
            let mut inner = self.inner.borrow_mut();
            inner.next_listener += 1;
            let id = inner.next_listener;
            inner.listeners.insert(id, Rc::new(listener));
            id
        };
        let inner = Rc::clone(&self.inner);
        move || {
            inner.borrow_mut().listeners.remove(&id);
        }
    }

    /// Post one action and receive its completion. Ids start at one and
    /// increment even across action kinds; no response is ever reused.
    pub fn action(
        &self,
        action: MandatoryUpdateAction,
        version: Option<String>,
        confirmation_revision: Option<u64>,
    ) -> Result<MandatoryActionResult, MandatoryActionPostError> {
        let mut inner = self.inner.borrow_mut();
        if inner.closed || inner.port.is_none() {
            return Err(MandatoryActionPostError::NotConnected);
        }
        inner.sequence += 1;
        let id = inner.sequence;
        let (sender, receiver) = oneshot::channel();
        inner.pending.insert(id, sender);
        let request = MandatoryActionRequest {
            id,
            action,
            version,
            confirmation_revision,
        };
        inner
            .port
            .as_mut()
            .expect("port presence checked before posting")
            .post_action(request);
        Ok(receiver)
    }

    /// The browser oracle closes the port on `pagehide`; pending requests do
    /// not synthesize failures and later input is inert.
    pub fn pagehide(&self) {
        let mut inner = self.inner.borrow_mut();
        if inner.closed {
            return;
        }
        inner.closed = true;
        if let Some(mut port) = inner.port.take() {
            port.close();
        }
    }

    pub fn is_connected(&self) -> bool {
        let inner = self.inner.borrow();
        !inner.closed && inner.port.is_some()
    }

    /// Test/integration introspection for proving that no completion was lost.
    pub fn pending_action_count(&self) -> usize {
        self.inner.borrow().pending.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[derive(Default)]
    struct RecordingPort {
        requests: Rc<RefCell<Vec<MandatoryActionRequest>>>,
        closes: Rc<RefCell<usize>>,
    }

    impl MandatoryFramePort for RecordingPort {
        fn post_action(&mut self, request: MandatoryActionRequest) {
            self.requests.borrow_mut().push(request);
        }

        fn close(&mut self) {
            *self.closes.borrow_mut() += 1;
        }
    }

    fn connected() -> (
        MandatoryUpdateFrame,
        Rc<RefCell<Vec<MandatoryActionRequest>>>,
        Rc<RefCell<usize>>,
    ) {
        let frame = MandatoryUpdateFrame::new();
        let requests = Rc::new(RefCell::new(Vec::new()));
        let closes = Rc::new(RefCell::new(0));
        let port = RecordingPort {
            requests: Rc::clone(&requests),
            closes: Rc::clone(&closes),
        };
        assert!(frame.connect(&MandatoryConnectProof::trusted_parent(), Box::new(port)));
        (frame, requests, closes)
    }

    #[test]
    fn accepts_only_one_exact_trusted_parent_connection() {
        let frame = MandatoryUpdateFrame::new();
        let port = |requests: Rc<RefCell<Vec<MandatoryActionRequest>>>| RecordingPort {
            requests,
            closes: Rc::new(RefCell::new(0)),
        };
        for mutate in [
            (|p: &mut MandatoryConnectProof| p.trusted = false) as fn(&mut MandatoryConnectProof),
            (|p| p.source_is_parent = false),
            (|p| p.origin = "dsh-app://shell".into()),
            (|p| p.message_type = "other".into()),
            (|p| p.port_count = 2),
        ] {
            let mut proof = MandatoryConnectProof::trusted_parent();
            mutate(&mut proof);
            assert!(!frame.connect(&proof, Box::new(port(Rc::new(RefCell::new(Vec::new()))))));
        }
        assert!(frame.connect(
            &MandatoryConnectProof::trusted_parent(),
            Box::new(port(Rc::new(RefCell::new(Vec::new())))),
        ));
        assert!(!frame.connect(
            &MandatoryConnectProof::trusted_parent(),
            Box::new(port(Rc::new(RefCell::new(Vec::new())))),
        ));
    }

    #[test]
    fn status_subscribe_and_results_follow_the_frame_contract() {
        let (frame, requests, closes) = connected();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let seen_in_listener = Rc::clone(&seen);
        let unsubscribe =
            frame.subscribe(move |state| seen_in_listener.borrow_mut().push(state.clone()));

        frame.receive_state(json!({ "policy": { "blocking": true }, "revision": 1 }));
        assert_eq!(seen.borrow().len(), 1);
        assert_eq!(
            futures::executor::block_on(frame.status()),
            json!({ "policy": { "blocking": true }, "revision": 1 })
        );

        let first = frame
            .action(MandatoryUpdateAction::Download, Some("1.2.3".into()), None)
            .unwrap();
        let second = frame
            .action(
                MandatoryUpdateAction::Install,
                Some("1.2.3".into()),
                Some(7),
            )
            .unwrap();
        assert_eq!(
            requests.borrow().as_slice(),
            [
                MandatoryActionRequest {
                    id: 1,
                    action: MandatoryUpdateAction::Download,
                    version: Some("1.2.3".into()),
                    confirmation_revision: None,
                },
                MandatoryActionRequest {
                    id: 2,
                    action: MandatoryUpdateAction::Install,
                    version: Some("1.2.3".into()),
                    confirmation_revision: Some(7),
                },
            ]
        );
        frame.receive_result(99, true);
        assert_eq!(frame.pending_action_count(), 2);
        frame.receive_result(1, true);
        assert!(matches!(futures::executor::block_on(first), Ok(Ok(()))));
        frame.receive_result(2, false);
        assert!(matches!(
            futures::executor::block_on(second),
            Ok(Err(MandatoryActionError))
        ));

        unsubscribe();
        frame.receive_state(json!({ "policy": { "blocking": false } }));
        assert_eq!(seen.borrow().len(), 1);
        frame.pagehide();
        assert_eq!(*closes.borrow(), 1);
        assert!(!frame.is_connected());
        assert!(matches!(
            frame.action(MandatoryUpdateAction::Refresh, None, None),
            Err(MandatoryActionPostError::NotConnected)
        ));
    }
}
