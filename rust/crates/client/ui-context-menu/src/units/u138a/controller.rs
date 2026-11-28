//! Shared single-popup controller (`client/index.ts`).

use std::{
    cell::{Cell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::{Rc, Weak},
    time::Duration,
};

use dsh_prelude::futures::{FutureExt, select_biased};
use dsh_ui_prelude::gpui::{BackgroundExecutor, ForegroundExecutor};

use super::{
    registry::{
        CancelToken, LocalSpawner, MenuContribution, MenuContributionRegistration, MenuRegistry,
        MenuResolution, MenuRuntime, Sleep, TimeoutMs,
    },
    store::{
        MENU_TRANSITION_DISMISS_MS, MENU_TRANSITION_PREPARE_MS, MENU_TRANSITION_REPLACE_MS,
        MenuStore, Notice, NoticeAction, SnapshotStore, Subscription,
    },
    types::{ContextMenuTarget, MenuPoint, MenuRun, menu_target_key},
};

/// Preparation budget while the Host sends none.
pub const ABSENT_RESOLUTION_TIMEOUT_MS: u64 = super::types::DEFAULT_RESOLUTION_TIMEOUT_MS;
/// Repeated pointer gestures within this Euclidean distance toggle the same target.
pub const REPEATED_GESTURE_DISTANCE_PX: f64 = 4.0;

/// Runtime and localization services needed by the native controller.
#[derive(Clone)]
pub struct ContextMenuControllerConfig {
    pub spawner: Rc<dyn LocalSpawner>,
    pub sleep: Sleep,
    /// Host-synced live preparation budget. Returning `None` uses the compatibility default.
    pub timeout_ms: TimeoutMs,
    /// Localized default action failure (`contextMenu.failed`).
    pub failure_text: Rc<dyn Fn() -> String>,
}

struct OpeningState {
    resolution: MenuResolution,
    target: ContextMenuTarget,
    point: MenuPoint,
    displayed: Cell<bool>,
    cancel: CancelToken,
    subscription: RefCell<Option<Subscription>>,
}

struct ControllerInner {
    store: MenuStore,
    registry: MenuRegistry,
    active_target: SnapshotStore<Option<ContextMenuTarget>>,
    opener: SnapshotStore<Option<String>>,
    active: RefCell<Option<Rc<OpeningState>>>,
    close_timer: RefCell<Option<CancelToken>>,
    next_notice: Cell<u64>,
    disposed: Cell<bool>,
    spawner: Rc<dyn LocalSpawner>,
    sleep: Sleep,
    failure_text: Rc<dyn Fn() -> String>,
}

impl ControllerInner {
    fn notify_failure(inner: &Rc<Self>, message: Option<String>) {
        let text = message.unwrap_or_else(|| (inner.failure_text)());
        notify(inner, &text, false, None);
    }
}

/// Optional text action retained by one notice.
pub struct MenuNoticeAction {
    pub label: String,
    pub run: MenuRun,
    pub failure_label: String,
}

/// Window-local menu capability. The controller owns the single shared popup,
/// while independent embedded occurrences remain available through [`Self::resolve`].
#[derive(Clone)]
pub struct ContextMenuController {
    inner: Rc<ControllerInner>,
}

/// Public window-local menu capability (`ContextMenus`).
pub trait ContextMenus {
    fn active(&self) -> SnapshotStore<Option<ContextMenuTarget>>;
    fn registered_kinds(&self) -> SnapshotStore<Vec<String>>;
    fn register(
        &self,
        contribution: MenuContribution,
    ) -> Result<MenuContributionRegistration, super::RegistryError>;
    fn open(&self, target: ContextMenuTarget, point: MenuPoint, button: Option<&str>);
    fn resolve(&self, target: ContextMenuTarget) -> Result<MenuResolution, super::RegistryError>;
    fn close(&self);
    fn notify(&self, text: &str, success: bool, action: Option<MenuNoticeAction>);
}

impl ContextMenus for ContextMenuController {
    fn active(&self) -> SnapshotStore<Option<ContextMenuTarget>> {
        ContextMenuController::active(self)
    }

    fn registered_kinds(&self) -> SnapshotStore<Vec<String>> {
        ContextMenuController::registered_kinds(self)
    }

    fn register(
        &self,
        contribution: MenuContribution,
    ) -> Result<MenuContributionRegistration, super::RegistryError> {
        ContextMenuController::register(self, contribution)
    }

    fn open(&self, target: ContextMenuTarget, point: MenuPoint, button: Option<&str>) {
        ContextMenuController::open(self, target, point, button);
    }

    fn resolve(&self, target: ContextMenuTarget) -> Result<MenuResolution, super::RegistryError> {
        ContextMenuController::resolve(self, target)
    }

    fn close(&self) {
        ContextMenuController::close(self);
    }

    fn notify(&self, text: &str, success: bool, action: Option<MenuNoticeAction>) {
        ContextMenuController::notify(self, text, success, action);
    }
}

impl ContextMenuController {
    pub fn new(config: ContextMenuControllerConfig) -> Self {
        let store = MenuStore::new();
        let inner = Rc::new_cyclic(|weak: &Weak<ControllerInner>| {
            let failed_weak = weak.clone();
            let failed = Rc::new(move |message: Option<String>| {
                if let Some(inner) = failed_weak.upgrade() {
                    ControllerInner::notify_failure(&inner, message);
                }
            });
            let timeout = config.timeout_ms.clone();
            let runtime = MenuRuntime {
                spawner: config.spawner.clone(),
                sleep: config.sleep.clone(),
                timeout_ms: Rc::new(move || timeout().or(Some(ABSENT_RESOLUTION_TIMEOUT_MS))),
                failed,
            };
            ControllerInner {
                store,
                registry: MenuRegistry::new(runtime),
                active_target: SnapshotStore::new(None),
                opener: SnapshotStore::new(None),
                active: RefCell::new(None),
                close_timer: RefCell::new(None),
                next_notice: Cell::new(0),
                disposed: Cell::new(false),
                spawner: config.spawner.clone(),
                sleep: config.sleep.clone(),
                failure_text: config.failure_text.clone(),
            }
        });
        Self { inner }
    }

    pub fn store(&self) -> MenuStore {
        self.inner.store.clone()
    }

    /// Captured target of the shared popup; `None` after dismissal.
    pub fn active(&self) -> SnapshotStore<Option<ContextMenuTarget>> {
        self.inner.active_target.clone()
    }

    /// Instance id of the shared button that opened the current popup.
    pub fn opener(&self) -> SnapshotStore<Option<String>> {
        self.inner.opener.clone()
    }

    /// Registered target kinds, updated synchronously without resolving actions.
    pub fn registered_kinds(&self) -> SnapshotStore<Vec<String>> {
        self.inner.registry.registered_kinds()
    }

    pub fn register(
        &self,
        contribution: MenuContribution,
    ) -> Result<MenuContributionRegistration, super::RegistryError> {
        self.inner.registry.register(contribution)
    }

    /// Resolve an embedded menu without opening the shared popup.
    pub fn resolve(
        &self,
        target: ContextMenuTarget,
    ) -> Result<MenuResolution, super::RegistryError> {
        self.inner.registry.resolve(target)
    }

    /// Open the shared popup. Repeated unowned gestures on the same target within
    /// four pixels close it instead.
    pub fn open(&self, target: ContextMenuTarget, point: MenuPoint, button: Option<&str>) {
        if self.inner.disposed.get() {
            return;
        }
        let repeated = if button.is_none() {
            let previous = self.inner.active.borrow().as_ref().map(|previous| {
                let distance = ((previous.point.x - point.x).powi(2)
                    + (previous.point.y - point.y).powi(2))
                .sqrt();
                distance <= REPEATED_GESTURE_DISTANCE_PX
                    && menu_target_key(&previous.target) == menu_target_key(&target)
            });
            previous == Some(true)
        } else {
            false
        };
        if repeated {
            self.close();
            return;
        }
        show(&self.inner, target, point);
        if let Some(button) = button {
            self.inner.opener.set(Some(button.to_owned()));
        }
    }

    /// Close the popup this button opened, or open a new one for its target.
    pub fn toggle_button(&self, button: &str, target: ContextMenuTarget, point: MenuPoint) {
        if self.inner.disposed.get() {
            return;
        }
        if self.inner.opener.snapshot().as_deref() == Some(button) {
            self.close();
        } else {
            self.open(target, point, Some(button));
        }
    }

    /// Close the shared popup and cancel its metadata queries.
    pub fn close(&self) {
        dismiss(&self.inner, false);
    }

    /// Select an action in the active shared resolution. Selection always retires
    /// the occurrence before execution feedback can open another menu.
    pub fn select(&self, id: &str) {
        let selected = self.inner.active.borrow_mut().take();
        self.inner.active_target.set(None);
        self.inner.opener.set(None);
        dismiss(&self.inner, false);
        if let Some(opening) = selected {
            opening.resolution.select(id);
            opening.resolution.dispose();
        }
    }

    /// Show localized feedback outside the originating surface.
    pub fn notify(&self, text: &str, success: bool, action: Option<MenuNoticeAction>) {
        notify(&self.inner, text, success, action);
    }

    /// Document `contextmenu` dismissal: unhandled nested native gestures close the popup.
    pub fn contextmenu_event(&self, default_prevented: bool) {
        if !default_prevented {
            self.close();
        }
    }

    /// Document pointer dismissal. Right-clicks, explicit trigger buttons, and menu
    /// panel presses are the popup owner's own gestures and do not close it here.
    pub fn pointer_down_event(
        &self,
        right_button: bool,
        on_context_menu_trigger: bool,
        inside_menu: bool,
    ) {
        if !right_button && !on_context_menu_trigger && !inside_menu {
            self.close();
        }
    }

    /// Escape while metadata is still preparing is captured by the menu owner.
    /// Returns whether the key event must be prevented and stopped.
    pub fn escape_keydown(&self) -> bool {
        let preparing =
            self.inner.active.borrow().is_some() && self.inner.store.snapshot().target.is_none();
        if preparing {
            self.close();
        }
        preparing
    }

    pub fn dispose(&self) {
        if self.inner.disposed.replace(true) {
            return;
        }
        cancel_opening(&self.inner);
        cancel_close_timer(&self.inner);
        self.inner.registry.dispose();
        self.inner.store.close();
    }
}

impl Drop for ContextMenuController {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn cancel_close_timer(inner: &Rc<ControllerInner>) {
    let timer = inner.close_timer.borrow_mut().take();
    if let Some(timer) = timer {
        timer.cancel();
    }
}

fn cancel_opening(inner: &Rc<ControllerInner>) {
    let opening = inner.active.borrow_mut().take();
    if let Some(opening) = opening {
        opening.cancel.cancel();
        opening.subscription.borrow_mut().take();
        opening.resolution.dispose();
    }
    inner.active_target.set(None);
    inner.opener.set(None);
}

fn schedule_close(inner: &Rc<ControllerInner>, delay_ms: u64) {
    let token = CancelToken::new();
    *inner.close_timer.borrow_mut() = Some(token.clone());
    let weak = Rc::downgrade(inner);
    let sleep = (inner.sleep)(Duration::from_millis(delay_ms));
    inner.spawner.spawn(Box::pin(async move {
        let mut cancelled = token.wait().map(|_| false).fuse();
        let mut elapsed = sleep.map(|_| true).fuse();
        let elapsed = select_biased! {
            outcome = cancelled => outcome,
            outcome = elapsed => outcome,
        };
        if elapsed && let Some(inner) = weak.upgrade() {
            inner.close_timer.borrow_mut().take();
            inner.store.close();
        }
    }));
}

fn dismiss(inner: &Rc<ControllerInner>, replacing: bool) {
    cancel_opening(inner);
    cancel_close_timer(inner);
    if inner.store.snapshot().target.is_none() {
        return;
    }
    inner.store.exit(replacing);
    schedule_close(
        inner,
        if replacing {
            MENU_TRANSITION_REPLACE_MS
        } else {
            MENU_TRANSITION_DISMISS_MS
        },
    );
}

fn show(inner: &Rc<ControllerInner>, target: ContextMenuTarget, point: MenuPoint) {
    dismiss(inner, true);
    let Ok(resolution) = inner.registry.resolve(target.clone()) else {
        return;
    };
    inner.active_target.set(Some(target.clone()));
    let opening = Rc::new(OpeningState {
        resolution,
        target: target.clone(),
        point,
        displayed: Cell::new(false),
        cancel: CancelToken::new(),
        subscription: RefCell::new(None),
    });
    let source = opening.resolution.source();
    let weak_inner = Rc::downgrade(inner);
    let weak_opening = Rc::downgrade(&opening);
    let publication = source.clone();
    let subscription = source.subscribe(Rc::new(move || {
        let Some(inner) = weak_inner.upgrade() else {
            return;
        };
        let Some(opening) = weak_opening.upgrade() else {
            return;
        };
        let current = inner
            .active
            .borrow()
            .as_ref()
            .is_some_and(|current| Rc::ptr_eq(current, &opening));
        if current && opening.displayed.get() {
            inner.store.items((*publication.snapshot()).clone());
        }
    }));
    *opening.subscription.borrow_mut() = Some(subscription);
    *inner.active.borrow_mut() = Some(opening.clone());

    let weak_inner = Rc::downgrade(inner);
    let weak_opening = Rc::downgrade(&opening);
    let cancel = opening.cancel.clone();
    let ready = opening.resolution.ready();
    let delay = (inner.sleep)(Duration::from_millis(MENU_TRANSITION_PREPARE_MS));
    inner.spawner.spawn(Box::pin(async move {
        let mut cancelled = cancel.wait().map(|_| false).fuse();
        let mut prepared = async move {
            ready.await;
            delay.await;
            true
        }
        .boxed_local()
        .fuse();
        let prepared = select_biased! {
            outcome = cancelled => outcome,
            outcome = prepared => outcome,
        };
        if !prepared {
            return;
        }
        let Some(inner) = weak_inner.upgrade() else {
            return;
        };
        let Some(opening) = weak_opening.upgrade() else {
            return;
        };
        let current = inner
            .active
            .borrow()
            .as_ref()
            .is_some_and(|current| Rc::ptr_eq(current, &opening));
        if !current {
            return;
        }
        cancel_close_timer(&inner);
        inner.store.open(opening.target.clone(), opening.point);
        opening.displayed.set(true);
        inner
            .store
            .items((*opening.resolution.source().snapshot()).clone());
    }));
}

fn notify(
    inner: &Rc<ControllerInner>,
    text: &str,
    success: bool,
    action: Option<MenuNoticeAction>,
) {
    if inner.disposed.get() {
        return;
    }
    let id = inner.next_notice.get() + 1;
    inner.next_notice.set(id);
    let action = action.map(|action| {
        let weak = Rc::downgrade(inner);
        NoticeAction {
            label: action.label,
            on_click: Rc::new(move || {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                if inner.disposed.get()
                    || inner
                        .store
                        .snapshot()
                        .notice
                        .as_ref()
                        .is_none_or(|n| n.id != id)
                {
                    return;
                }
                inner.store.notify(None);
                let failure = action.failure_label.clone();
                match catch_unwind(AssertUnwindSafe(|| (action.run)())) {
                    Ok(future) => {
                        let weak = Rc::downgrade(&inner);
                        inner.spawner.spawn(Box::pin(async move {
                            if future.await.is_err()
                                && let Some(inner) = weak.upgrade()
                            {
                                notify(&inner, &failure, false, None);
                            }
                        }));
                    }
                    Err(_) => notify(&inner, &failure, false, None),
                }
            }),
        }
    });
    inner.store.notify(Some(Notice {
        id,
        text: text.to_owned(),
        success,
        action,
    }));
}

/// [`LocalSpawner`] backed by GPUI's main-thread executor. Menu callbacks may
/// capture `Rc` state exactly like browser closures, so they intentionally do
/// not use the background thread pool.
pub struct GpuiForegroundSpawner {
    executor: ForegroundExecutor,
}

impl GpuiForegroundSpawner {
    pub fn new(executor: ForegroundExecutor) -> Self {
        Self { executor }
    }
}

impl LocalSpawner for GpuiForegroundSpawner {
    fn spawn(&self, task: dsh_prelude::futures::future::LocalBoxFuture<'static, ()>) {
        self.executor.spawn(task).detach();
    }
}

/// Construct the production controller runtime from GPUI executors. The
/// foreground executor owns ordering-sensitive menu work; GPUI's testable timer
/// supplies transition and preparation deadlines.
pub fn gpui_controller_config(
    foreground: ForegroundExecutor,
    background: BackgroundExecutor,
    timeout_ms: TimeoutMs,
    failure_text: Rc<dyn Fn() -> String>,
) -> ContextMenuControllerConfig {
    ContextMenuControllerConfig {
        spawner: Rc::new(GpuiForegroundSpawner::new(foreground)),
        sleep: Rc::new(move |duration| background.timer(duration).boxed_local()),
        timeout_ms,
        failure_text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u138a::{MenuAction, sync_run};
    use dsh_prelude::{
        futures::{self, executor::LocalPool, task::LocalSpawnExt as _},
        serde_json::json,
    };

    struct PoolSpawner(futures::executor::LocalSpawner);
    impl LocalSpawner for PoolSpawner {
        fn spawn(&self, task: dsh_prelude::futures::future::LocalBoxFuture<'static, ()>) {
            self.0.spawn_local(task).unwrap();
        }
    }

    fn fixture() -> (LocalPool, ContextMenuController) {
        let pool = LocalPool::new();
        let controller = ContextMenuController::new(ContextMenuControllerConfig {
            spawner: Rc::new(PoolSpawner(pool.spawner())),
            sleep: Rc::new(|_| futures::future::ready(()).boxed_local()),
            timeout_ms: Rc::new(|| Some(1000)),
            failure_text: Rc::new(|| "failed".to_owned()),
        });
        (pool, controller)
    }

    fn target(id: &str) -> ContextMenuTarget {
        ContextMenuTarget::new("extension", json!({"id":id}))
    }

    #[test]
    fn repeated_nearby_unowned_gesture_closes_and_distant_gesture_replaces() {
        let (mut pool, controller) = fixture();
        controller.open(target("same"), MenuPoint { x: 10.0, y: 10.0 }, None);
        pool.run();
        assert_eq!(
            controller.active().snapshot().as_ref(),
            &Some(target("same"))
        );
        controller.open(target("same"), MenuPoint { x: 14.0, y: 10.0 }, None);
        assert_eq!(controller.active().snapshot().as_ref(), &None);
        controller.open(target("same"), MenuPoint { x: 10.0, y: 10.0 }, None);
        controller.open(target("same"), MenuPoint { x: 15.0, y: 10.0 }, None);
        assert_eq!(
            controller.active().snapshot().as_ref(),
            &Some(target("same"))
        );
    }

    #[test]
    fn opening_publishes_actions_and_selection_disposes_the_occurrence() {
        let (mut pool, controller) = fixture();
        let runs = Rc::new(Cell::new(0));
        let count = runs.clone();
        let mut action = MenuAction::new("copy", "Copy");
        action.run = Some(sync_run(move || count.set(count.get() + 1)));
        let _registration = controller
            .register(MenuContribution::synchronous(
                "owner",
                "extension",
                0,
                move |_| vec![action.clone()],
            ))
            .unwrap();
        controller.open(target("clicked"), MenuPoint { x: 1.0, y: 2.0 }, None);
        pool.run();
        assert_eq!(controller.store().snapshot().items[0].id, "owner/copy");
        controller.select("owner/copy");
        pool.run();
        assert_eq!(runs.get(), 1);
        assert_eq!(controller.active().snapshot().as_ref(), &None);
    }

    #[test]
    fn stale_notice_actions_do_not_run_and_failures_replace_feedback() {
        let (mut pool, controller) = fixture();
        let runs = Rc::new(Cell::new(0));
        let count = runs.clone();
        controller.notify(
            "Saved",
            true,
            Some(MenuNoticeAction {
                label: "Show".into(),
                failure_label: "Reveal failed".into(),
                run: sync_run(move || count.set(count.get() + 1)),
            }),
        );
        let action = controller
            .store()
            .snapshot()
            .notice
            .as_ref()
            .unwrap()
            .action
            .clone()
            .unwrap();
        controller.notify("New", false, None);
        (action.on_click)();
        assert_eq!(runs.get(), 0);
        controller.notify(
            "Saved",
            true,
            Some(MenuNoticeAction {
                label: "Show".into(),
                failure_label: "Reveal failed".into(),
                run: sync_fallible(),
            }),
        );
        let action = controller
            .store()
            .snapshot()
            .notice
            .as_ref()
            .unwrap()
            .action
            .clone()
            .unwrap();
        (action.on_click)();
        pool.run();
        assert_eq!(
            controller.store().snapshot().notice.as_ref().unwrap().text,
            "Reveal failed"
        );
    }

    fn sync_fallible() -> MenuRun {
        Rc::new(|| Box::pin(async { Err(()) }))
    }
}
