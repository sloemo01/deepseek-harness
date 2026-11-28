//! Browser tab controller and Session-scoped persisted state.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::frame::{BrowserFrameState, MemoryBrowserFrame, empty_browser_frame};
use super::model::{
    BrowserAddressFailure, BrowserTabState, BrowserTarget, current_browser_target,
    parse_browser_address,
};

/// Live tab state; navigation comes from its provider and draft validation stays local.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserControllerState {
    pub frame: BrowserFrameState,
    /// Saved address offered for explicit restoration before any page has been requested.
    pub restore_target: Option<BrowserTarget>,
    pub address_failure: Option<BrowserAddressFailure>,
    pub address_revision: u64,
}

/// Serializable per-tab browser snapshots.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserState {
    pub by_tab: BTreeMap<String, BrowserTabState>,
}

impl BrowserState {
    pub fn replace(&mut self, tab_id: &str, state: BrowserTabState) {
        self.by_tab.insert(tab_id.to_owned(), state);
    }

    pub fn forget(&mut self, tab_id: &str) {
        self.by_tab.remove(tab_id);
    }
}

/// Shared store handle used while the slot-store migration seam is assembled.
pub type SharedBrowserStore = Rc<RefCell<BrowserState>>;

/// Owns input validation, restore behavior, persistence checkpoints and page lifetime.
pub struct BrowserController {
    tab_id: String,
    application_origin: String,
    frame: MemoryBrowserFrame,
    store: SharedBrowserStore,
    checkpoint: Option<BrowserTabState>,
    restore_target: Option<BrowserTarget>,
    address_failure: Option<BrowserAddressFailure>,
    address_revision: u64,
    started: bool,
    disposed: bool,
}

impl BrowserController {
    pub fn new(
        tab_id: impl Into<String>,
        application_origin: impl Into<String>,
        initial: Option<BrowserTabState>,
        store: SharedBrowserStore,
    ) -> Self {
        let checkpoint = initial.clone();
        Self {
            tab_id: tab_id.into(),
            application_origin: application_origin.into(),
            frame: MemoryBrowserFrame::new(initial),
            store,
            restore_target: current_browser_target(checkpoint.as_ref()).cloned(),
            checkpoint,
            address_failure: None,
            address_revision: 0,
            started: false,
            disposed: false,
        }
    }

    pub fn state(&self) -> BrowserControllerState {
        BrowserControllerState {
            frame: if self.disposed {
                empty_browser_frame()
            } else {
                self.frame.state()
            },
            restore_target: self.restore_target.clone(),
            address_failure: self.address_failure,
            address_revision: self.address_revision,
        }
    }

    /// Persist the restored checkpoint when the body mounts, even before navigation starts.
    pub fn mount(&mut self) {
        self.publish_checkpoint();
    }

    /// Consume initial navigation once; a saved checkpoint alone never starts a page.
    pub fn start(&mut self, initial_url: Option<&str>) {
        if self.started || self.disposed {
            return;
        }
        self.started = true;
        if let Some(initial_url) = initial_url {
            self.load_url(initial_url);
        }
    }

    /// Validate an address before navigation, publishing invalid input for correction.
    pub fn load_url(&mut self, value: &str) {
        if self.disposed {
            return;
        }
        match parse_browser_address(value, Some(&self.application_origin)) {
            Ok(target) => {
                self.command();
                self.frame.load_url(target);
                self.after_frame_change(true);
            }
            Err(reason) => self.address_failed(reason),
        }
    }

    /// Load the saved address only after an explicit restore action.
    pub fn restore(&mut self) {
        if let Some(target) = self.restore_target.clone() {
            self.load_url(&target.url);
        }
    }

    pub fn go_back(&mut self) {
        if self.disposed {
            return;
        }
        self.command();
        self.frame.go_back();
        self.after_frame_change(true);
    }

    pub fn go_forward(&mut self) {
        if self.disposed {
            return;
        }
        self.command();
        self.frame.go_forward();
        self.after_frame_change(true);
    }

    /// Restore a saved address, or reload the already requested page.
    pub fn reload(&mut self) {
        if self.restore_target.is_some() {
            self.restore();
            return;
        }
        if self.disposed {
            return;
        }
        self.command();
        self.frame.reload();
        self.after_frame_change(true);
    }

    pub fn set_sandbox(&mut self, enabled: bool) {
        if self.disposed {
            return;
        }
        self.command();
        self.frame.set_sandbox(enabled);
        self.after_frame_change(false);
    }

    /// Carrier load observation, accepted by generation inside the frame.
    pub fn handle_loaded(&mut self, revision: u64) {
        self.frame.handle_loaded(revision);
        self.after_frame_change(false);
    }

    /// Carrier failure observation, carrying its native diagnostic when available.
    pub fn handle_load_failed(
        &mut self,
        revision: u64,
        code: Option<i32>,
        description: Option<String>,
    ) {
        self.frame.handle_load_failed(revision, code, description);
        self.after_frame_change(false);
    }

    /// Open requests emitted by a page are validated through the same allowlist.
    /// A valid URL is returned for the caller/sidebar to open as a new tab.
    pub fn open_requested(&mut self, value: &str) -> Option<String> {
        match parse_browser_address(value, Some(&self.application_origin)) {
            Ok(target) => Some(target.url),
            Err(reason) => {
                self.address_failed(reason);
                None
            }
        }
    }

    pub fn dispose(&mut self) {
        if self.disposed {
            return;
        }
        self.disposed = true;
        self.frame.dispose();
    }

    pub fn tab_id(&self) -> &str {
        &self.tab_id
    }

    pub fn frame(&self) -> &MemoryBrowserFrame {
        &self.frame
    }

    fn command(&mut self) {
        self.address_failure = None;
        self.address_revision += 1;
    }

    fn address_failed(&mut self, reason: BrowserAddressFailure) {
        self.address_failure = Some(reason);
    }

    fn after_frame_change(&mut self, clear_restore: bool) {
        let frame = self.frame.state();
        if frame.target.is_some() {
            if clear_restore || self.restore_target.is_some() {
                self.restore_target = None;
            }
        } else {
            self.restore_target = current_browser_target(self.checkpoint.as_ref()).cloned();
        }
        let snapshot = self.frame.navigation_state();
        self.checkpoint = Some(snapshot.clone());
        self.store.borrow_mut().replace(&self.tab_id, snapshot);
    }

    fn publish_checkpoint(&mut self) {
        if let Some(checkpoint) = self.checkpoint.clone() {
            self.store.borrow_mut().replace(&self.tab_id, checkpoint);
        }
    }
}

/// Own tab-occurrence controllers behind Session-scoped callbacks.
#[derive(Default)]
pub struct BrowserControllers {
    controllers: BTreeMap<String, BrowserController>,
}

impl BrowserControllers {
    pub fn mount(
        &mut self,
        tab_id: &str,
        application_origin: &str,
        initial: Option<BrowserTabState>,
        store: SharedBrowserStore,
        initial_url: Option<&str>,
    ) -> &mut BrowserController {
        let controller = self
            .controllers
            .entry(tab_id.to_owned())
            .or_insert_with(|| BrowserController::new(tab_id, application_origin, initial, store));
        controller.mount();
        controller.start(initial_url);
        controller
    }

    pub fn controller(&self, tab_id: &str) -> Option<&BrowserController> {
        self.controllers.get(tab_id)
    }

    pub fn controller_mut(&mut self, tab_id: &str) -> Option<&mut BrowserController> {
        self.controllers.get_mut(tab_id)
    }

    /// Forget a tab's live controller; `keep_state` distinguishes reload/plugin
    /// disposal from authoritative layout removal.
    pub fn close(&mut self, tab_id: &str, store: &SharedBrowserStore, tab_still_open: bool) {
        if let Some(mut controller) = self.controllers.remove(tab_id) {
            controller.dispose();
            if !tab_still_open {
                store.borrow_mut().forget(tab_id);
            }
        }
    }

    pub fn dispose_all(&mut self) {
        for (_, mut controller) in std::mem::take(&mut self.controllers) {
            controller.dispose();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u169b::model::BrowserNavigationStatus;

    #[test]
    fn restore_is_explicit_and_checkpointed() {
        let store: SharedBrowserStore = Rc::new(RefCell::new(BrowserState::default()));
        let mut first = BrowserController::new("tab1", "https://dsh.local", None, store.clone());
        first.start(Some("example.com"));
        let saved = store.borrow().by_tab.get("tab1").cloned().unwrap();
        let mut restored =
            BrowserController::new("tab1", "https://dsh.local", Some(saved), store.clone());
        assert!(restored.state().restore_target.is_some());
        assert!(restored.state().frame.target.is_none());
        restored.restore();
        assert!(restored.state().frame.target.is_some());
        assert!(restored.state().restore_target.is_none());
    }

    #[test]
    fn invalid_input_is_retained_for_correction() {
        let store: SharedBrowserStore = Rc::new(RefCell::new(BrowserState::default()));
        let mut controller = BrowserController::new("tab1", "https://dsh.local", None, store);
        controller.load_url("file:///tmp/a");
        assert_eq!(
            controller.state().address_failure,
            Some(BrowserAddressFailure::Protocol)
        );
        controller.load_url("example.com");
        assert_eq!(controller.state().address_failure, None);
        assert!(matches!(
            controller.frame.navigation_state().navigation,
            BrowserNavigationStatus::Loading { .. }
        ));
    }
}
