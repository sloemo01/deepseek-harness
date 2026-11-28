//! Inspector-owned native reveal and scrolling state machine.
//!
//! The browser oracle used animation frames, `scrollend`, and Web Animations. GPUI
//! integration owns those clocks and native scrolling; this unit owns the exact
//! candidate fallback, hidden-section expansion order, quiet-period settlement,
//! interruption keys, and flash opacity sequence. Hosts call `animation_frame`,
//! `scroll_event`, `scroll_end`, `quiet_timeout`, and `animation_finish` at the
//! corresponding native points.

use std::collections::HashSet;

use super::picker::ScrollableChatElement;
use super::reveal_target::InspectorChatTarget;
use super::scene::{
    SceneRect, displayed, find_chat_targets, place_chat_highlight, visible_chat_rect,
};

pub const SCROLL_QUIET_MS: u64 = 150;
pub const REVEAL_FLASH_DURATION_MS: u64 = 700;
pub const REVEAL_FLASH_OPACITY: [f64; 4] = [0.65, 0.1, 0.5, 0.0];
pub const SCROLL_KEYS: [&str; 8] = [
    "ArrowUp",
    "ArrowDown",
    "PageUp",
    "PageDown",
    "Home",
    "End",
    " ",
    "Escape",
];

/// Native element operations required by reveal. Implementations must not mutate
/// Chat content geometry except through the platform scroll/reveal operations.
pub trait RevealableChatElement: ScrollableChatElement {
    fn dispatch_before_match(&self);
    fn scroll_into_view_center(&self, smooth: bool);
    fn freeze_scroll_position(&self);
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InspectorRevealPresentation {
    pub highlight: Option<SceneRect>,
    pub flashing: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevealHostAction {
    None,
    ScheduleAnimationFrame,
    ScheduleQuietTimeout,
}

enum RevealPhase<E> {
    Idle,
    Initial {
        targets: Vec<InspectorChatTarget>,
    },
    QueuedFlash {
        row: E,
        root: E,
        targets: Vec<InspectorChatTarget>,
    },
    Scrolling {
        row: E,
        root: E,
        targets: Vec<InspectorChatTarget>,
        moving: HashSet<E>,
        settled_frame: bool,
    },
    Flashing,
}

/// Owns one deferred reveal and overlay-level flash.
pub struct InspectorChatRevealer<E> {
    get_root: Box<dyn Fn() -> Option<E> + Send + Sync>,
    reduced_motion: Box<dyn Fn() -> bool + Send + Sync>,
    phase: RevealPhase<E>,
    presentation: InspectorRevealPresentation,
}

impl<E> InspectorChatRevealer<E>
where
    E: RevealableChatElement + std::hash::Hash + Eq,
{
    pub fn new(
        get_root: impl Fn() -> Option<E> + Send + Sync + 'static,
        reduced_motion: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            get_root: Box::new(get_root),
            reduced_motion: Box::new(reduced_motion),
            phase: RevealPhase::Idle,
            presentation: InspectorRevealPresentation::default(),
        }
    }

    pub fn presentation(&self) -> InspectorRevealPresentation {
        self.presentation
    }

    /// Reveal the first usable occurrence, falling back to the displayed Chat column.
    /// The host schedules one animation frame when this returns `ScheduleAnimationFrame`.
    pub fn reveal(&mut self, targets: Vec<InspectorChatTarget>) -> RevealHostAction {
        self.dispose();
        self.phase = RevealPhase::Initial { targets };
        RevealHostAction::ScheduleAnimationFrame
    }

    /// Cancel pending native scrolling and remove the Inspector-owned overlay.
    pub fn dispose(&mut self) {
        if let RevealPhase::Scrolling { .. } = &self.phase {
            self.interrupt_scroll_positions();
        }
        self.phase = RevealPhase::Idle;
        self.presentation = InspectorRevealPresentation::default();
    }

    fn interrupt_scroll_positions(&mut self) {
        let RevealPhase::Scrolling { row, .. } = &self.phase else {
            return;
        };
        let mut current = row.parent();
        while let Some(parent) = current {
            if parent.connected()
                && (parent.scroll_height() > parent.client_height()
                    || parent.scroll_width() > parent.client_width())
            {
                parent.freeze_scroll_position();
            }
            current = parent.parent();
        }
    }

    /// Execute one host animation frame.
    pub fn animation_frame<S>(&mut self, scene: &S) -> RevealHostAction
    where
        S: super::scene::InspectorChatScene<E> + ?Sized,
    {
        let phase = std::mem::replace(&mut self.phase, RevealPhase::Idle);
        match phase {
            RevealPhase::Initial { targets } => {
                let Some(root) = (self.get_root)() else {
                    return RevealHostAction::None;
                };
                for initial in find_chat_targets(&root, &targets) {
                    if !root.contains(&initial) {
                        continue;
                    }
                    let mut hidden = Vec::new();
                    let mut current = Some(initial.clone());
                    while let Some(element) = current {
                        if element == root {
                            break;
                        }
                        if element.attr("hidden").as_deref() == Some("until-found") {
                            hidden.push(element.clone());
                        }
                        current = element.parent();
                    }
                    if !hidden.is_empty() || visible_chat_rect(&initial, scene.viewport()).is_none()
                    {
                        if let Some(scroller) = closest_attr(&root, "data-conversation-scroll") {
                            scroller.dispatch_before_match();
                        }
                    }
                    for element in hidden.into_iter().rev() {
                        element.dispatch_before_match();
                    }
                    if (self.get_root)() != Some(root.clone()) {
                        return RevealHostAction::None;
                    }
                    let row = if root.contains(&initial) {
                        Some(initial.clone())
                    } else {
                        find_chat_targets(&root, &targets)
                            .into_iter()
                            .find(|candidate| has_rendered_box(candidate))
                    };
                    let Some(row) = row else {
                        continue;
                    };
                    if !has_rendered_box(&row) {
                        continue;
                    }
                    if visible_chat_rect(&row, scene.viewport()).is_none() {
                        if !(self.reduced_motion)() {
                            row.scroll_into_view_center(true);
                            self.phase = RevealPhase::Scrolling {
                                row,
                                root,
                                targets,
                                moving: HashSet::new(),
                                settled_frame: false,
                            };
                            return RevealHostAction::ScheduleQuietTimeout;
                        }
                        row.scroll_into_view_center(false);
                    }
                    self.phase = RevealPhase::QueuedFlash { row, root, targets };
                    return RevealHostAction::ScheduleAnimationFrame;
                }
                if displayed(&root) && visible_chat_rect(&root, scene.viewport()).is_some() {
                    self.phase = RevealPhase::QueuedFlash {
                        row: root.clone(),
                        root,
                        targets,
                    };
                    return RevealHostAction::ScheduleAnimationFrame;
                }
                RevealHostAction::None
            }
            RevealPhase::QueuedFlash { row, root, targets } => {
                if (self.get_root)() != Some(root.clone()) {
                    self.dispose();
                    return RevealHostAction::None;
                }
                if self.flash(&row, scene) {
                    return RevealHostAction::None;
                }
                for candidate in find_chat_targets(&root, &targets) {
                    if candidate != row && self.flash(&candidate, scene) {
                        return RevealHostAction::None;
                    }
                }
                if row != root && self.flash(&root, scene) {
                    return RevealHostAction::None;
                }
                self.dispose();
                RevealHostAction::None
            }
            RevealPhase::Scrolling {
                row,
                root,
                targets,
                moving,
                ..
            } => {
                if moving.is_empty() {
                    self.phase = RevealPhase::QueuedFlash { row, root, targets };
                    RevealHostAction::ScheduleAnimationFrame
                } else {
                    self.phase = RevealPhase::Scrolling {
                        row,
                        root,
                        targets,
                        moving,
                        settled_frame: false,
                    };
                    RevealHostAction::None
                }
            }
            RevealPhase::Idle | RevealPhase::Flashing => RevealHostAction::None,
        }
    }

    /// Record a native scroll event belonging to a reveal ancestor.
    pub fn scroll_event(&mut self, element: &E) -> RevealHostAction {
        let scrolls_reveal_ancestor = scroll_ancestor_in_phase(element, &self.phase);
        let RevealPhase::Scrolling { moving, .. } = &mut self.phase else {
            return RevealHostAction::None;
        };
        if scrolls_reveal_ancestor {
            moving.insert(element.clone());
            RevealHostAction::ScheduleQuietTimeout
        } else {
            RevealHostAction::None
        }
    }

    /// Record native `scrollend`; when every moving scrollport ends, the host must
    /// schedule the animation frame represented by the return value.
    pub fn scroll_end(&mut self, element: &E) -> RevealHostAction {
        let RevealPhase::Scrolling {
            moving,
            settled_frame,
            ..
        } = &mut self.phase
        else {
            return RevealHostAction::None;
        };
        if !moving.remove(element) || !moving.is_empty() || *settled_frame {
            return RevealHostAction::None;
        }
        *settled_frame = true;
        RevealHostAction::ScheduleAnimationFrame
    }

    /// A no-op scroll and platforms without scrollend release after the exact quiet period.
    pub fn quiet_timeout(&mut self) -> RevealHostAction {
        let RevealPhase::Scrolling { .. } = &self.phase else {
            return RevealHostAction::None;
        };
        let phase = std::mem::replace(&mut self.phase, RevealPhase::Idle);
        if let RevealPhase::Scrolling {
            row, root, targets, ..
        } = phase
        {
            self.phase = RevealPhase::QueuedFlash { row, root, targets };
            RevealHostAction::ScheduleAnimationFrame
        } else {
            RevealHostAction::None
        }
    }

    /// User input interrupts smooth scrolling. Non-scroll keys are ignored exactly.
    pub fn interrupt_input(&mut self, key: Option<&str>) {
        if key.is_some_and(|key| !SCROLL_KEYS.contains(&key)) {
            return;
        }
        self.dispose();
    }

    /// Native flash completion.
    pub fn animation_finish(&mut self) {
        if matches!(self.phase, RevealPhase::Flashing) {
            self.dispose();
        }
    }

    fn flash<S>(&mut self, row: &E, scene: &S) -> bool
    where
        S: super::scene::InspectorChatScene<E> + ?Sized,
    {
        if (self.reduced_motion)() {
            self.dispose();
            return true;
        }
        if !displayed(row) {
            return false;
        }
        let Some(rect) = place_chat_highlight(row, scene.viewport()) else {
            return false;
        };
        self.presentation.highlight = Some(rect);
        self.presentation.flashing = true;
        self.phase = RevealPhase::Flashing;
        true
    }
}

fn closest_attr<E: RevealableChatElement>(element: &E, attr: &str) -> Option<E> {
    let mut current = Some(element.clone());
    while let Some(candidate) = current {
        if candidate.has_attr(attr) {
            return Some(candidate);
        }
        current = candidate.parent();
    }
    None
}

fn scroll_ancestor_in_phase<E: RevealableChatElement>(element: &E, phase: &RevealPhase<E>) -> bool {
    let RevealPhase::Scrolling { row, .. } = phase else {
        return false;
    };
    let mut current = row.parent();
    while let Some(parent) = current {
        if parent == *element {
            return true;
        }
        current = parent.parent();
    }
    false
}

/// Whether the row is displayed and has a nonzero native content box.
pub fn has_rendered_box<E: RevealableChatElement>(element: &E) -> bool {
    if !displayed(element) {
        return false;
    }
    let bounds = element.bounds();
    bounds.width > 0.0 && bounds.height > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u068c::scene::{InspectorChatElement, InspectorChatScene, SceneSize};
    use std::sync::{Arc, Mutex, RwLock};

    #[derive(Debug)]
    struct Inner {
        parent: RwLock<Option<R>>,
        children: RwLock<Vec<R>>,
        attrs: std::collections::HashMap<String, String>,
        bounds: RwLock<SceneRect>,
        scrolls: Mutex<Vec<bool>>,
    }
    #[derive(Clone, Debug)]
    struct R(Arc<Inner>);
    impl R {
        fn new(attrs: &[(&str, &str)], bounds: SceneRect) -> Self {
            Self(Arc::new(Inner {
                parent: RwLock::new(None),
                children: RwLock::new(Vec::new()),
                attrs: attrs
                    .iter()
                    .map(|(k, v)| ((*k).into(), (*v).into()))
                    .collect(),
                bounds: RwLock::new(bounds),
                scrolls: Mutex::new(Vec::new()),
            }))
        }
        fn child(&self, child: &Self) -> Self {
            *child.0.parent.write().expect("parent") = Some(self.clone());
            self.0
                .children
                .write()
                .expect("children")
                .push(child.clone());
            child.clone()
        }
    }
    impl PartialEq for R {
        fn eq(&self, other: &Self) -> bool {
            Arc::ptr_eq(&self.0, &other.0)
        }
    }
    impl Eq for R {}
    impl std::hash::Hash for R {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            Arc::as_ptr(&self.0).hash(state)
        }
    }
    impl InspectorChatElement for R {
        fn parent(&self) -> Option<Self> {
            self.0.parent.read().expect("parent").clone()
        }
        fn children(&self) -> Vec<Self> {
            self.0.children.read().expect("children").clone()
        }
        fn attr(&self, name: &str) -> Option<String> {
            self.0.attrs.get(name).cloned()
        }
        fn connected(&self) -> bool {
            true
        }
        fn display_style(&self) -> String {
            "block".into()
        }
        fn visibility_style(&self) -> String {
            "visible".into()
        }
        fn bounds(&self) -> SceneRect {
            *self.0.bounds.read().expect("bounds")
        }
    }
    impl ScrollableChatElement for R {
        fn scroll_top(&self) -> f64 {
            0.0
        }
        fn scroll_left(&self) -> f64 {
            0.0
        }
        fn client_width(&self) -> f64 {
            100.0
        }
        fn client_height(&self) -> f64 {
            100.0
        }
        fn scroll_width(&self) -> f64 {
            100.0
        }
        fn scroll_height(&self) -> f64 {
            100.0
        }
        fn line_scale(&self) -> f64 {
            1.0
        }
        fn scroll_by_instant(&self, _top: f64, _left: f64) {}
    }
    impl RevealableChatElement for R {
        fn dispatch_before_match(&self) {}
        fn scroll_into_view_center(&self, smooth: bool) {
            self.0.scrolls.lock().expect("scrolls").push(smooth);
        }
        fn freeze_scroll_position(&self) {}
    }
    struct Scene;
    impl InspectorChatScene<R> for Scene {
        fn main_chat_flow_candidates(&self) -> Vec<R> {
            Vec::new()
        }
        fn elements_from_point(&self, _x: f64, _y: f64) -> Vec<R> {
            Vec::new()
        }
        fn viewport(&self) -> SceneSize {
            SceneSize {
                width: 200.0,
                height: 200.0,
            }
        }
    }

    #[test]
    fn reveal_waits_for_a_frame_then_flashes_the_matched_box() {
        let root = R::new(
            &[],
            SceneRect {
                left: 0.0,
                top: 0.0,
                width: 100.0,
                height: 100.0,
            },
        );
        root.child(&R::new(
            &[("data-chat-node-key", "node")],
            SceneRect {
                left: 5.0,
                top: 5.0,
                width: 20.0,
                height: 20.0,
            },
        ));
        let current = Arc::new(Mutex::new(None));
        let get_root = {
            let current = current.clone();
            move || current.lock().expect("current").clone()
        };
        let mut revealer = InspectorChatRevealer::new(get_root, || false);
        assert_eq!(
            revealer.reveal(vec![InspectorChatTarget {
                node_key: Some("node".into()),
                ..Default::default()
            }]),
            RevealHostAction::ScheduleAnimationFrame
        );
        *current.lock().expect("current") = Some(root);
        assert_eq!(
            revealer.animation_frame(&Scene),
            RevealHostAction::ScheduleAnimationFrame
        );
        assert_eq!(revealer.animation_frame(&Scene), RevealHostAction::None);
        assert_eq!(
            revealer.presentation().highlight,
            Some(SceneRect {
                left: 5.0,
                top: 5.0,
                width: 20.0,
                height: 20.0
            })
        );
        assert!(revealer.presentation().flashing);
        assert_eq!(REVEAL_FLASH_OPACITY, [0.65, 0.1, 0.5, 0.0]);
        assert_eq!(REVEAL_FLASH_DURATION_MS, 700);
    }

    #[test]
    fn offscreen_rows_smooth_scroll_before_their_flash() {
        let root = R::new(
            &[],
            SceneRect {
                left: 0.0,
                top: 0.0,
                width: 100.0,
                height: 100.0,
            },
        );
        let child = root.child(&R::new(
            &[("data-chat-node-key", "node")],
            SceneRect {
                left: 0.0,
                top: 300.0,
                width: 20.0,
                height: 20.0,
            },
        ));
        let root_for_callback = root.clone();
        let mut revealer =
            InspectorChatRevealer::new(move || Some(root_for_callback.clone()), || false);
        assert_eq!(
            revealer.reveal(vec![InspectorChatTarget {
                node_key: Some("node".into()),
                ..Default::default()
            }]),
            RevealHostAction::ScheduleAnimationFrame
        );
        assert_eq!(
            revealer.animation_frame(&Scene),
            RevealHostAction::ScheduleQuietTimeout
        );
        assert_eq!(child.0.scrolls.lock().expect("scrolls").as_slice(), &[true]);
        assert_eq!(
            revealer.quiet_timeout(),
            RevealHostAction::ScheduleAnimationFrame
        );
    }
}
