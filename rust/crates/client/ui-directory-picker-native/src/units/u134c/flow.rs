//! Renderless native-directory flow state and its GPUI adapter.
//!
//! The TypeScript implementation is a React component whose only output is the
//! operating-system dialog it launches. This module keeps the edge/settlement
//! state machine platform-neutral and isolates GPUI lifetime integration in
//! [`NativeDirectoryFlow`].

use std::fmt;
use std::future::Future;
use std::rc::Rc;

use dsh_prelude::futures::future::LocalBoxFuture;
use dsh_ui_prelude::gpui::{Context, Empty, IntoElement, Render, Window};

/// Opaque directory path exactly as the picker wire/local bridge reports it.
///
/// This deliberately remains a string rather than a local `PathBuf`: ordinary
/// Web composition can carry a Host path whose syntax belongs to another
/// operating system, and the flow must not reinterpret or normalize it.
pub type DirectoryPath = String;

/// One chooser answer: a picked path, `None` for cancellation, or the exact
/// displayable failure text reported by the picker boundary.
pub type PickResult = Result<Option<DirectoryPath>, String>;

/// Future returned by the injected single-directory chooser.
pub type PickFuture = LocalBoxFuture<'static, PickResult>;

type PickFn = Rc<dyn Fn() -> PickFuture>;

/// Injected face of the native chooser, mirroring `NativeFlowInjected` in the
/// TypeScript client. Cloning the face reuses the same picker operation, just
/// as the source closure is shared by every generated slot object.
#[derive(Clone)]
pub struct NativeFlowInjected {
    pick: PickFn,
}

impl NativeFlowInjected {
    /// Wrap a chooser function whose futures may have any concrete type.
    pub fn new<F, Fut>(pick: F) -> Self
    where
        F: Fn() -> Fut + 'static,
        Fut: Future<Output = PickResult> + 'static,
    {
        let pick = Rc::new(pick);
        Self::from_boxed(Rc::new(move || {
            let future = pick();
            Box::pin(async move { future.await }) as PickFuture
        }))
    }

    /// Wrap an already type-erased chooser function.
    pub fn from_boxed(pick: PickFn) -> Self {
        Self { pick }
    }

    /// Test and adapter helper for a picker whose answer is already known.
    pub fn ready(result: PickResult) -> Self {
        Self::new(move || {
            let result = result.clone();
            async move { result }
        })
    }

    /// Open the chooser. There is deliberately no cancellation argument: the
    /// source wire has no per-request abort and an already-open native dialog
    /// survives its browser/flow owner.
    pub fn pick(&self) -> PickFuture {
        (self.pick)()
    }
}

impl fmt::Debug for NativeFlowInjected {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NativeFlowInjected")
            .finish_non_exhaustive()
    }
}

/// Owner conversation props for one directory-flow request.
///
/// `busy` is part of the external owner contract even though this renderless
/// occupant does not branch on it. The callbacks are replaceable on every
/// props update; settlement always reads the newest values.
#[derive(Clone)]
pub struct DirectoryFlowOwnerProps {
    pub open: bool,
    pub busy: bool,
    pub on_picked: Rc<dyn Fn(DirectoryPath)>,
    pub on_cancel: Rc<dyn Fn()>,
    pub on_error: Rc<dyn Fn(String)>,
}

impl DirectoryFlowOwnerProps {
    pub fn new(
        open: bool,
        busy: bool,
        on_picked: impl Fn(DirectoryPath) + 'static,
        on_cancel: impl Fn() + 'static,
        on_error: impl Fn(String) + 'static,
    ) -> Self {
        Self {
            open,
            busy,
            on_picked: Rc::new(on_picked),
            on_cancel: Rc::new(on_cancel),
            on_error: Rc::new(on_error),
        }
    }
}

impl fmt::Debug for DirectoryFlowOwnerProps {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DirectoryFlowOwnerProps")
            .field("open", &self.open)
            .field("busy", &self.busy)
            .finish_non_exhaustive()
    }
}

/// Identity of one launched chooser. Settlement must present the original
/// token so a discarded/replaced flow cannot consume an answer.
pub struct Request(Rc<()>);

/// Platform-neutral outcome of one settled chooser.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Picked(DirectoryPath),
    Cancelled,
    Failed(String),
}

/// Exact rising-edge state machine behind the flow occupant.
///
/// While `open` remains true only the first edge launches. Withdrawing `open`
/// re-arms the next edge, but does not cancel or invalidate an already running
/// chooser; consequently close/reopen can leave more than one request pending,
/// matching the source contract.
#[derive(Default)]
pub struct Flow {
    armed: bool,
    pending: Vec<Rc<()>>,
}

impl Flow {
    /// Observe the current `open` prop and return a request token when this
    /// rising edge must launch one chooser.
    pub fn update(&mut self, open: bool) -> Option<Request> {
        if !open {
            self.armed = false;
            return None;
        }
        if self.armed {
            return None;
        }
        self.armed = true;
        let request = Rc::new(());
        self.pending.push(request.clone());
        Some(Request(request))
    }

    /// Settle one launched request. Answers belonging to another flow (for
    /// example a flow discarded by HMR or an ownership replacement) are
    /// ignored wholesale rather than reported to the current owner.
    pub fn settle(&mut self, request: Request, result: PickResult) -> Option<Outcome> {
        let index = self
            .pending
            .iter()
            .position(|pending| Rc::ptr_eq(pending, &request.0))?;
        self.pending.swap_remove(index);
        Some(match result {
            Ok(Some(path)) => Outcome::Picked(path),
            Ok(None) => Outcome::Cancelled,
            Err(error) => Outcome::Failed(error),
        })
    }

    pub fn is_armed(&self) -> bool {
        self.armed
    }

    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }
}

/// GPUI renderless occupant equivalent to the React `NativeDirectoryFlow`.
///
/// The view renders [`Empty`]. Chooser tasks are detached because GPUI tasks
/// cannot close the platform dialog; if this entity is dropped, its weak handle
/// makes the late answer land nowhere, exactly like the source unmount path.
pub struct NativeDirectoryFlow {
    flow: Flow,
    owner: DirectoryFlowOwnerProps,
    injected: NativeFlowInjected,
}

impl NativeDirectoryFlow {
    /// Create the occupant and perform the initial rising-edge launch when the
    /// owner is already open.
    pub fn new(
        owner: DirectoryFlowOwnerProps,
        injected: NativeFlowInjected,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            flow: Flow::default(),
            owner,
            injected,
        };
        this.drive(cx);
        this
    }

    /// Replace the complete owner/injected props. The newest owner callbacks
    /// are stored before any pending settlement is observed, while an injected
    /// face identity change alone never relaunches a still-open request.
    pub fn replace_props(
        &mut self,
        owner: DirectoryFlowOwnerProps,
        injected: NativeFlowInjected,
        cx: &mut Context<Self>,
    ) {
        self.owner = owner;
        self.injected = injected;
        self.drive(cx);
    }

    /// Update only the owner conversation, retaining the same chooser face.
    pub fn replace_owner(&mut self, owner: DirectoryFlowOwnerProps, cx: &mut Context<Self>) {
        self.owner = owner;
        self.drive(cx);
    }

    pub fn owner(&self) -> &DirectoryFlowOwnerProps {
        &self.owner
    }

    pub fn pending_len(&self) -> usize {
        self.flow.pending_len()
    }

    fn drive(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.flow.update(self.owner.open) else {
            return;
        };
        let picking = self.injected.pick();
        cx.spawn(async move |view, cx| {
            let result = picking.await;
            let _ = view.update(cx, |view, _cx| view.settle(request, result));
        })
        .detach();
    }

    fn settle(&mut self, request: Request, result: PickResult) {
        let Some(outcome) = self.flow.settle(request, result) else {
            return;
        };
        match outcome {
            Outcome::Picked(path) => (self.owner.on_picked)(path),
            Outcome::Cancelled => (self.owner.on_cancel)(),
            Outcome::Failed(error) => (self.owner.on_error)(error),
        }
    }
}

impl Render for NativeDirectoryFlow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_open_edge_launches_once_and_replacement_drops_the_old_answer() {
        let mut original = Flow::default();
        let request = original.update(true).unwrap();
        assert!(original.update(true).is_none());
        let mut replacement = Flow::default();
        let valid = replacement.update(true).unwrap();
        assert!(replacement.settle(request, Ok(None)).is_none());
        assert_eq!(
            replacement.settle(valid, Ok(Some("folder".into()))),
            Some(Outcome::Picked("folder".into()))
        );
        assert!(replacement.update(true).is_none());
        replacement.update(false);
        assert!(replacement.update(true).is_some());
    }

    #[test]
    fn withdrawing_open_rearms_without_cancelling_the_prior_pick() {
        let mut flow = Flow::default();
        let first = flow.update(true).unwrap();
        flow.update(false);
        let second = flow.update(true).unwrap();
        assert!(flow.update(true).is_none());
        assert_eq!(flow.pending_len(), 2);
        assert_eq!(flow.settle(first, Ok(None)), Some(Outcome::Cancelled));
        assert_eq!(
            flow.settle(second, Err("denied".into())),
            Some(Outcome::Failed("denied".into()))
        );
        assert_eq!(flow.pending_len(), 0);
    }

    #[test]
    fn injected_face_invokes_the_same_picker_operation() {
        let calls = Rc::new(std::cell::Cell::new(0));
        let count = calls.clone();
        let injected = NativeFlowInjected::new(move || {
            count.set(count.get() + 1);
            async { Ok(None) }
        });
        let clone = injected.clone();
        dsh_prelude::futures::executor::block_on(injected.pick()).unwrap();
        dsh_prelude::futures::executor::block_on(clone.pick()).unwrap();
        assert_eq!(calls.get(), 2);
    }
}
