//! Platform-neutral measurement and drag-state behavior for Session drop zones.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::wire::{PaneId, SessionDrag, SessionDropTarget, SessionId};

/// JavaScript `Math.round` for the finite layout values used here: halves go
/// toward positive infinity, unlike Rust's away-from-zero `f64::round`.
fn js_round(value: f64) -> f64 {
    (value + 0.5).floor()
}

/// A CSS-layout rectangle in viewport pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeasureRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl MeasureRect {
    pub fn right(self) -> f64 {
        self.left + self.width
    }
}

/// One visible dockkit pane inside the measured right Sidebar.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneMeasure {
    pub pane_id: PaneId,
    pub rect: MeasureRect,
}

/// The right-Sidebar panel belonging to one Session, in document order among panels.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarPanelMeasure {
    pub session_id: SessionId,
    pub open: bool,
    pub rect: MeasureRect,
    /// Descendant panes in document order.
    pub panes: Vec<PaneMeasure>,
}

/// The browser-document measurements consumed by `dropTargets` in the oracle.
/// Native shell adapters produce this from the GPUI frame hitboxes/layout.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameMeasure {
    pub viewport_width: f64,
    pub viewport_height: f64,
    pub panels: Vec<SidebarPanelMeasure>,
}

/// Measure where a dragged Session can land in the on-screen Session's right Sidebar.
///
/// `column` is the navigation column the dragged row left; targets never reach
/// left of it. This is a statement-for-statement port of the oracle's DOM math.
pub fn drop_targets(
    frame: &FrameMeasure,
    on_screen: &str,
    column: Option<MeasureRect>,
) -> Vec<SessionDropTarget> {
    let inset = js_round(column.map(MeasureRect::right).unwrap_or(0.0));
    let panel = frame
        .panels
        .iter()
        .find(|panel| panel.session_id == on_screen);
    if panel.is_some_and(|panel| panel.open) {
        let panes: Vec<&PaneMeasure> = panel
            .into_iter()
            .flat_map(|panel| panel.panes.iter())
            .filter(|pane| pane.rect.width > 0.0 && pane.rect.height > 0.0)
            .collect();
        if !panes.is_empty() {
            return panes
                .into_iter()
                .map(|pane| SessionDropTarget {
                    pane_id: Some(pane.pane_id.clone()),
                    left: js_round(pane.rect.left),
                    top: js_round(pane.rect.top),
                    width: js_round(pane.rect.width),
                    height: js_round(pane.rect.height),
                })
                .collect();
        }
    }

    // A collapsed panel keeps its resolved width; zero means it cannot fit beside the conversation.
    let viewport = frame.viewport_width;
    let width = js_round(panel.map(|panel| panel.rect.width).unwrap_or(0.0));
    let left = inset.max(if width > 0.0 { viewport - width } else { inset });
    let top = js_round(column.map(|column| column.top).unwrap_or(0.0));
    vec![SessionDropTarget {
        pane_id: None,
        left,
        top,
        width: 0.0f64.max(viewport - left),
        height: 0.0f64.max(frame.viewport_height - top),
    }]
}

/// Minimal parent-chain abstraction needed by `frameColumnOf` without a DOM.
pub trait ShellElement {
    fn parent(&self) -> Option<Self>
    where
        Self: Sized;
    fn has_direct_shell_overlay(&self) -> bool;
}

/// Find the frame column holding a dragged row: the frame's child that is a
/// sibling of its overlay layer.
pub fn frame_column_of<E>(node: E) -> Option<E>
where
    E: ShellElement + Clone,
{
    let mut element = node.clone();
    let mut parent = node.parent();
    while let Some(current_parent) = parent {
        if current_parent.has_direct_shell_overlay() {
            return Some(element);
        }
        element = current_parent.clone();
        parent = current_parent.parent();
    }
    None
}

type Listeners = Arc<Mutex<HashMap<usize, Arc<dyn Fn() + Send + Sync>>>>;

/// Bare observable corresponding to the oracle's `HostObservable<SessionDrag | undefined>`.
#[derive(Clone)]
pub struct SessionDragObservable {
    inner: Arc<Mutex<TrackerState>>,
    listeners: Listeners,
    next_listener: Arc<AtomicUsize>,
}

struct TrackerState {
    current: Option<SessionDrag>,
}

impl SessionDragObservable {
    pub fn get_snapshot(&self) -> Option<SessionDrag> {
        self.inner
            .lock()
            .expect("session drag state poisoned")
            .current
            .clone()
    }

    /// Subscribe to invalidation. Dropping or calling the returned closure unsubscribes.
    pub fn subscribe(
        &self,
        listener: impl Fn() + Send + Sync + 'static,
    ) -> impl Fn() + Send + Sync {
        let id = self.next_listener.fetch_add(1, Ordering::Relaxed);
        self.listeners
            .lock()
            .expect("session drag listeners poisoned")
            .insert(id, Arc::new(listener));
        let listeners = self.listeners.clone();
        move || {
            listeners
                .lock()
                .expect("session drag listeners poisoned")
                .remove(&id);
        }
    }
}

/// Tracks Session rows dragged from the Session list while another Session is on screen.
///
/// The browser oracle subscribes to document `dragstart`, `dragend`, `drop`, and
/// `mousemove`. Native adapters call the same-named methods from GPUI drag
/// lifecycle events; the publication rules are unchanged.
pub struct SessionDragTracker<M>
where
    M: Fn() -> Option<SessionId>,
{
    mounted: M,
    state: Arc<Mutex<TrackerState>>,
    listeners: Listeners,
    next_listener: Arc<AtomicUsize>,
    disposed: AtomicBool,
}

impl<M> SessionDragTracker<M>
where
    M: Fn() -> Option<SessionId>,
{
    pub fn new(mounted: M) -> Self {
        Self {
            mounted,
            state: Arc::new(Mutex::new(TrackerState { current: None })),
            listeners: Arc::new(Mutex::new(HashMap::new())),
            next_listener: Arc::new(AtomicUsize::new(0)),
            disposed: AtomicBool::new(false),
        }
    }

    pub fn observable(&self) -> SessionDragObservable {
        SessionDragObservable {
            inner: self.state.clone(),
            listeners: self.listeners.clone(),
            next_listener: self.next_listener.clone(),
        }
    }

    /// Subscribe to invalidation. The returned closure unsubscribes.
    pub fn subscribe(
        &self,
        listener: impl Fn() + Send + Sync + 'static,
    ) -> impl Fn() + Send + Sync {
        let id = self.next_listener.fetch_add(1, Ordering::Relaxed);
        self.listeners
            .lock()
            .expect("session drag listeners poisoned")
            .insert(id, Arc::new(listener));
        let listeners = self.listeners.clone();
        move || {
            listeners
                .lock()
                .expect("session drag listeners poisoned")
                .remove(&id);
        }
    }

    fn notify(&self) {
        let callbacks: Vec<Arc<dyn Fn() + Send + Sync>> = self
            .listeners
            .lock()
            .expect("session drag listeners poisoned")
            .values()
            .cloned()
            .collect();
        for listener in callbacks {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener()));
        }
    }

    fn publish_none(&self) {
        let mut state = self.state.lock().expect("session drag state poisoned");
        if state.current.is_none() {
            return;
        }
        state.current = None;
        drop(state);
        self.notify();
    }

    fn publish_drag(&self, drag: SessionDrag) {
        self.state
            .lock()
            .expect("session drag state poisoned")
            .current = Some(drag);
        // A valid dragstart always constructs a fresh object in the oracle, so
        // object-identity publication notifies even when all fields are equal.
        self.notify();
    }

    /// The row's source handler has already supplied the Session id when this bubbles.
    pub fn drag_start(
        &self,
        dragged_session: Option<SessionId>,
        frame: &FrameMeasure,
        column: Option<MeasureRect>,
    ) {
        if self.disposed.load(Ordering::Relaxed) {
            return;
        }
        let on_screen = (self.mounted)();
        if dragged_session.as_deref().unwrap_or("").is_empty()
            || on_screen.is_none()
            || on_screen == dragged_session
        {
            self.publish_none();
            return;
        }
        let session_id = dragged_session.expect("nonempty dragged session");
        let targets = drop_targets(frame, &on_screen.expect("mounted session"), column);
        self.publish_drag(SessionDrag {
            session_id,
            targets,
        });
    }

    /// `dragend` always ends tracking.
    pub fn drag_end(&self) {
        if !self.disposed.load(Ordering::Relaxed) {
            self.publish_none();
        }
    }

    /// `drop` always ends tracking.
    pub fn drop(&self) {
        self.drag_end();
    }

    /// A source row unmounted mid-drag can fire dragend on a detached node;
    /// the first button-free mouse move after the drag clears the zone instead.
    pub fn mouse_move(&self, buttons: u16) {
        if buttons == 0 {
            self.drag_end();
        }
    }

    /// Detach document listeners. In the native adaptation this fences every
    /// future event method while leaving the observable itself readable.
    pub fn dispose(&self) {
        self.disposed.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn rect(left: f64, top: f64, width: f64, height: f64) -> MeasureRect {
        MeasureRect {
            left,
            top,
            width,
            height,
        }
    }

    #[test]
    fn open_sidebar_measures_each_visible_pane() {
        let frame = FrameMeasure {
            viewport_width: 1200.0,
            viewport_height: 800.0,
            panels: vec![SidebarPanelMeasure {
                session_id: "screen".into(),
                open: true,
                rect: rect(800.0, 0.0, 400.0, 800.0),
                panes: vec![
                    PaneMeasure {
                        pane_id: "empty".into(),
                        rect: rect(0.0, 0.0, 0.0, 10.0),
                    },
                    PaneMeasure {
                        pane_id: "a".into(),
                        rect: rect(800.2, 1.2, 199.6, 799.5),
                    },
                    PaneMeasure {
                        pane_id: "b".into(),
                        rect: rect(1000.0, 1.0, 200.0, 799.0),
                    },
                ],
            }],
        };
        assert_eq!(
            drop_targets(&frame, "screen", None),
            vec![
                SessionDropTarget {
                    pane_id: Some("a".into()),
                    left: 800.0,
                    top: 1.0,
                    width: 200.0,
                    height: 800.0,
                },
                SessionDropTarget {
                    pane_id: Some("b".into()),
                    left: 1000.0,
                    top: 1.0,
                    width: 200.0,
                    height: 799.0,
                },
            ]
        );
    }

    #[test]
    fn collapsed_sidebar_uses_panel_width_never_left_of_column() {
        let frame = FrameMeasure {
            viewport_width: 1200.0,
            viewport_height: 800.0,
            panels: vec![SidebarPanelMeasure {
                session_id: "screen".into(),
                open: false,
                rect: rect(1200.0, 0.0, 320.0, 800.0),
                panes: vec![],
            }],
        };
        assert_eq!(
            drop_targets(&frame, "screen", Some(rect(0.0, 52.4, 280.0, 747.6))),
            vec![SessionDropTarget {
                pane_id: None,
                left: 880.0,
                top: 52.0,
                width: 320.0,
                height: 748.0,
            }]
        );
    }

    #[test]
    fn missing_or_zero_width_panel_opens_from_navigation_inset() {
        let frame = FrameMeasure {
            viewport_width: 900.0,
            viewport_height: 600.0,
            panels: vec![],
        };
        assert_eq!(
            drop_targets(&frame, "screen", Some(rect(0.0, 10.0, 250.0, 590.0))),
            vec![SessionDropTarget {
                pane_id: None,
                left: 250.0,
                top: 10.0,
                width: 650.0,
                height: 590.0,
            }]
        );
    }

    #[derive(Clone)]
    struct Node {
        id: usize,
        parent: Option<std::rc::Rc<Node>>,
        overlay: bool,
    }

    impl ShellElement for Node {
        fn parent(&self) -> Option<Self> {
            self.parent.as_deref().cloned()
        }

        fn has_direct_shell_overlay(&self) -> bool {
            self.overlay
        }
    }

    #[test]
    fn frame_column_is_child_sibling_of_overlay_layer() {
        let frame = std::rc::Rc::new(Node {
            id: 2,
            parent: None,
            overlay: true,
        });
        let column = std::rc::Rc::new(Node {
            id: 1,
            parent: Some(frame.clone()),
            overlay: false,
        });
        let row = Node {
            id: 0,
            parent: Some(column),
            overlay: false,
        };
        assert_eq!(frame_column_of(row).map(|node| node.id), Some(1));
        assert_eq!(frame_column_of((*frame).clone()).map(|node| node.id), None);
    }

    #[test]
    fn tracker_publishes_drag_and_clears_once() {
        let tracker = SessionDragTracker::new(|| Some("screen".to_owned()));
        let notifications = Arc::new(AtomicUsize::new(0));
        let count = notifications.clone();
        let unsubscribe = tracker.subscribe(move || {
            count.fetch_add(1, Ordering::Relaxed);
        });
        let frame = FrameMeasure {
            viewport_width: 1000.0,
            viewport_height: 700.0,
            panels: vec![],
        };
        tracker.drag_start(Some("dragged".into()), &frame, None);
        let drag = tracker.observable().get_snapshot().expect("drag");
        assert_eq!(drag.session_id, "dragged");
        assert_eq!(notifications.load(Ordering::Relaxed), 1);
        tracker.drag_end();
        tracker.drag_end();
        assert_eq!(notifications.load(Ordering::Relaxed), 2);
        assert_eq!(tracker.observable().get_snapshot(), None);
        unsubscribe();
    }

    #[test]
    fn tracker_rejects_same_or_unmounted_session() {
        let tracker = SessionDragTracker::new(|| Some("screen".to_owned()));
        let frame = FrameMeasure::default();
        tracker.drag_start(Some("screen".into()), &frame, None);
        assert_eq!(tracker.observable().get_snapshot(), None);
        tracker.drag_start(Some("".into()), &frame, None);
        assert_eq!(tracker.observable().get_snapshot(), None);
    }
}
