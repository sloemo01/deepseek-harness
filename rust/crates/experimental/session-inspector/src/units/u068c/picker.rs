//! One-shot Inspector picking state machine over the native Chat hit-test facade.
//!
//! GPUI integration renders the returned mask/preview rectangles as native overlay
//! elements and forwards pointer, wheel, keyboard, focus, resize, and mutation
//! notifications into these methods. Event suppression is part of that adapter
//! contract; this state machine owns the exact selection, cancellation, hit-test,
//! preview, and scroll-forwarding decisions.

use super::reveal_target::InspectorPickTarget;
use super::scene::{
    InspectorChatElement, InspectorChatScene, SceneRect, displayed, in_chat, match_chat_element,
    place_chat_highlight,
};

/// Scroll metrics and mutation owned by a native scrollport.
pub trait ScrollableChatElement: InspectorChatElement {
    fn scroll_top(&self) -> f64;
    fn scroll_left(&self) -> f64;
    fn client_width(&self) -> f64;
    fn client_height(&self) -> f64;
    fn scroll_width(&self) -> f64;
    fn scroll_height(&self) -> f64;
    /// Parsed line-height, or parsed font-size when line-height is normal/missing.
    fn line_scale(&self) -> f64;
    fn scroll_by_instant(&self, top: f64, left: f64);
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InspectorPickerPresentation {
    pub mask: Option<SceneRect>,
    pub pick_highlight: Option<SceneRect>,
}

/// Owns the mask, preview, and geometry verification for one picking gesture.
pub struct InspectorChatPicker<E> {
    get_root: Box<dyn Fn() -> Option<E> + Send + Sync>,
    owner: E,
    picked: Box<dyn Fn(InspectorPickTarget) -> bool + Send + Sync>,
    cancelled: Box<dyn Fn() + Send + Sync>,
    released: Box<dyn Fn() + Send + Sync>,
    root: Option<E>,
    presentation: InspectorPickerPresentation,
}

impl<E> InspectorChatPicker<E>
where
    E: ScrollableChatElement,
{
    pub fn new(
        get_root: impl Fn() -> Option<E> + Send + Sync + 'static,
        owner: E,
        picked: impl Fn(InspectorPickTarget) -> bool + Send + Sync + 'static,
        cancelled: impl Fn() + Send + Sync + 'static,
        released: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            get_root: Box::new(get_root),
            owner,
            picked: Box::new(picked),
            cancelled: Box::new(cancelled),
            released: Box::new(released),
            root: None,
            presentation: InspectorPickerPresentation::default(),
        }
    }

    pub fn presentation(&self) -> InspectorPickerPresentation {
        self.presentation
    }

    pub fn active(&self) -> bool {
        self.presentation.mask.is_some()
    }

    /// Begin picking in the visible main Chat.
    pub fn start<S>(&mut self, scene: &S) -> bool
    where
        S: InspectorChatScene<E> + ?Sized,
    {
        let Some(root) = (self.get_root)() else {
            return false;
        };
        if !displayed(&root) || !displayed(&self.owner) {
            return false;
        }
        let Some(mask) = place_chat_highlight(&root, scene.viewport()) else {
            return false;
        };
        self.root = Some(root);
        self.presentation.mask = Some(mask);
        self.presentation.pick_highlight = None;
        true
    }

    /// Remove overlay state without invoking the cancellation callback.
    pub fn dispose(&mut self) {
        self.root = None;
        self.presentation = InspectorPickerPresentation::default();
        (self.released)();
    }

    /// Stop the gesture and clear its owning panel's picking state.
    pub fn cancel(&mut self) {
        if !self.active() {
            return;
        }
        self.dispose();
        (self.cancelled)();
    }

    fn current_root(&self) -> Option<E> {
        let root = self.root.clone()?;
        ((self.get_root)() == Some(root.clone()) && displayed(&root) && displayed(&self.owner))
            .then_some(root)
    }

    /// Geometry or tree mutation verification.
    pub fn verify<S>(&mut self, scene: &S)
    where
        S: InspectorChatScene<E> + ?Sized,
    {
        if !self.active() {
            return;
        }
        let placement = self
            .current_root()
            .and_then(|root| place_chat_highlight(&root, scene.viewport()));
        if let Some(rect) = placement {
            self.presentation.mask = Some(rect);
        } else {
            self.cancel();
        }
    }

    /// Scroll/resize invalidates the hover preview and then verifies the mask.
    pub fn position<S>(&mut self, scene: &S)
    where
        S: InspectorChatScene<E> + ?Sized,
    {
        self.presentation.pick_highlight = None;
        self.verify(scene);
    }

    fn hit<S>(&mut self, scene: &S, x: f64, y: f64) -> Option<(E, E)>
    where
        S: InspectorChatScene<E> + ?Sized,
    {
        if !self.active() {
            return None;
        }
        let root = match self.current_root() {
            Some(root) => root,
            None => {
                self.cancel();
                return None;
            }
        };
        let element = scene
            .elements_from_point(x, y)
            .into_iter()
            .find(|element| {
                !element.has_attr("data-session-inspector-picker")
                    && !element.has_attr("data-session-inspector-highlight")
            })?;
        in_chat(&element, &root).then_some((element, root))
    }

    /// Hover hit-test below the mask and update the preview.
    pub fn pointer_move<S>(&mut self, scene: &S, x: f64, y: f64)
    where
        S: InspectorChatScene<E> + ?Sized,
    {
        let hit = self.hit(scene, x, y);
        let matched = hit.and_then(|(element, root)| match_chat_element(&element, &root));
        self.presentation.pick_highlight =
            matched.and_then(|(element, _)| place_chat_highlight(&element, scene.viewport()));
    }

    /// Consume a primary click only when the owning panel accepts the target.
    pub fn click<S>(&mut self, scene: &S, x: f64, y: f64, button: i16)
    where
        S: InspectorChatScene<E> + ?Sized,
    {
        if button != 0 {
            return;
        }
        let hit = self.hit(scene, x, y);
        let matched = hit.and_then(|(element, root)| match_chat_element(&element, &root));
        if let Some((_, target)) = matched {
            if (self.picked)(target) {
                self.dispose();
            }
        }
    }

    /// Forward wheel movement to the innermost underlying scrollport that can move.
    pub fn wheel<S>(
        &mut self,
        scene: &S,
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
        delta_mode: WheelDeltaMode,
    ) where
        S: InspectorChatScene<E> + ?Sized,
    {
        let hit = self.hit(scene, x, y);
        let Some((element, _)) = hit else {
            return;
        };
        let mut current = Some(element);
        while let Some(candidate) = current {
            if !(candidate.has_attr("data-conversation-scroll")
                || candidate.has_attr("data-step-process-body"))
            {
                current = candidate.parent();
                continue;
            }
            let vertical = if delta_y < 0.0 {
                candidate.scroll_top() > 0.0
            } else {
                candidate.scroll_top() + candidate.client_height() < candidate.scroll_height()
            };
            let horizontal = if delta_x < 0.0 {
                candidate.scroll_left() > 0.0
            } else {
                candidate.scroll_left() + candidate.client_width() < candidate.scroll_width()
            };
            if !((delta_y != 0.0 && vertical) || (delta_x != 0.0 && horizontal)) {
                current = candidate.parent();
                continue;
            }
            let scale = match delta_mode {
                WheelDeltaMode::Pixel => 1.0,
                WheelDeltaMode::Line => candidate.line_scale(),
                WheelDeltaMode::Page => candidate.client_height(),
            };
            candidate.scroll_by_instant(delta_y * scale, delta_x * scale);
            break;
        }
    }

    /// Escape cancels; other keys pass through without affecting the gesture.
    pub fn key_down(&mut self, key: &str) {
        if key == "Escape" {
            self.cancel();
        }
    }

    /// Window blur cancellation.
    pub fn blur(&mut self) {
        self.cancel();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WheelDeltaMode {
    Pixel,
    Line,
    Page,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u068c::scene::SceneSize;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, RwLock};

    #[derive(Debug)]
    struct Inner {
        parent: RwLock<Option<P>>,
        children: RwLock<Vec<P>>,
        attrs: HashMap<String, String>,
        bounds: RwLock<SceneRect>,
        scroll_top: RwLock<f64>,
        scroll_left: RwLock<f64>,
        line_scale: f64,
        scrolls: Mutex<Vec<(f64, f64)>>,
    }

    #[derive(Clone, Debug)]
    struct P(Arc<Inner>);

    impl P {
        fn new(attrs: &[(&str, &str)], bounds: SceneRect) -> Self {
            Self(Arc::new(Inner {
                parent: RwLock::new(None),
                children: RwLock::new(Vec::new()),
                attrs: attrs
                    .iter()
                    .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                    .collect(),
                bounds: RwLock::new(bounds),
                scroll_top: RwLock::new(10.0),
                scroll_left: RwLock::new(10.0),
                line_scale: 20.0,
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

    impl PartialEq for P {
        fn eq(&self, other: &Self) -> bool {
            Arc::ptr_eq(&self.0, &other.0)
        }
    }
    impl Eq for P {}
    impl std::hash::Hash for P {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            Arc::as_ptr(&self.0).hash(state)
        }
    }

    impl InspectorChatElement for P {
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

    impl ScrollableChatElement for P {
        fn scroll_top(&self) -> f64 {
            *self.0.scroll_top.read().expect("scroll top")
        }
        fn scroll_left(&self) -> f64 {
            *self.0.scroll_left.read().expect("scroll left")
        }
        fn client_width(&self) -> f64 {
            400.0
        }
        fn client_height(&self) -> f64 {
            300.0
        }
        fn scroll_width(&self) -> f64 {
            800.0
        }
        fn scroll_height(&self) -> f64 {
            1000.0
        }
        fn line_scale(&self) -> f64 {
            self.0.line_scale
        }
        fn scroll_by_instant(&self, top: f64, left: f64) {
            self.0.scrolls.lock().expect("scrolls").push((top, left));
        }
    }

    struct Fixture {
        owner: P,
        root: P,
        scroller: P,
        hit: P,
    }

    struct TestScene {
        hit: P,
    }

    impl InspectorChatScene<P> for TestScene {
        fn main_chat_flow_candidates(&self) -> Vec<P> {
            vec![]
        }
        fn elements_from_point(&self, _x: f64, _y: f64) -> Vec<P> {
            vec![self.hit.clone()]
        }
        fn viewport(&self) -> SceneSize {
            SceneSize {
                width: 400.0,
                height: 300.0,
            }
        }
    }

    fn fixture() -> Fixture {
        let owner = P::new(
            &[],
            SceneRect {
                left: 0.0,
                top: 0.0,
                width: 20.0,
                height: 20.0,
            },
        );
        let view = P::new(
            &[("data-slot", "conversation.view")],
            SceneRect {
                left: 0.0,
                top: 0.0,
                width: 400.0,
                height: 300.0,
            },
        );
        let scroller = view.child(&P::new(
            &[("data-conversation-scroll", "")],
            SceneRect {
                left: 0.0,
                top: 0.0,
                width: 400.0,
                height: 300.0,
            },
        ));
        let root = scroller.child(&P::new(
            &[("data-chat-flow", "")],
            SceneRect {
                left: 0.0,
                top: 0.0,
                width: 400.0,
                height: 300.0,
            },
        ));
        let group = root.child(&P::new(
            &[("data-chat-group-key", "group"), ("data-chat-turn", "3")],
            SceneRect {
                left: 0.0,
                top: 0.0,
                width: 400.0,
                height: 200.0,
            },
        ));
        let node = group.child(&P::new(
            &[
                ("data-chat-node-key", "node"),
                ("data-chat-group-part", "reasoning"),
                ("data-chat-flow-kind", "assistant-step"),
            ],
            SceneRect {
                left: 5.0,
                top: 10.0,
                width: 300.0,
                height: 100.0,
            },
        ));
        let call = node.child(&P::new(
            &[("data-chat-call-id", "call")],
            SceneRect {
                left: 10.0,
                top: 20.0,
                width: 200.0,
                height: 80.0,
            },
        ));
        let action = call.child(&P::new(
            &[],
            SceneRect {
                left: 20.0,
                top: 30.0,
                width: 50.0,
                height: 20.0,
            },
        ));
        Fixture {
            owner,
            root: root.clone(),
            scroller,
            hit: action,
        }
    }

    #[test]
    fn hit_tests_below_the_mask_and_consumes_accepted_selection() {
        let fixture = fixture();
        let root = fixture.root.clone();
        let scene = TestScene {
            hit: fixture.hit.clone(),
        };
        let picked_targets = Arc::new(Mutex::new(Vec::new()));
        let picked = {
            let picked_targets = picked_targets.clone();
            move |target| {
                picked_targets.lock().expect("picked targets").push(target);
                true
            }
        };
        let mut picker = InspectorChatPicker::new(
            move || Some(root.clone()),
            fixture.owner.clone(),
            picked,
            || {},
            || {},
        );
        assert!(picker.start(&scene));
        assert_eq!(
            picker.presentation().mask,
            Some(SceneRect {
                left: 0.0,
                top: 0.0,
                width: 400.0,
                height: 300.0,
            })
        );
        picker.pointer_move(&scene, 30.0, 40.0);
        assert_eq!(
            picker.presentation().pick_highlight,
            Some(SceneRect {
                left: 10.0,
                top: 20.0,
                width: 200.0,
                height: 80.0,
            })
        );
        picker.click(&scene, 30.0, 40.0, 0);
        let targets = picked_targets.lock().expect("picked targets");
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].node_key.as_deref(), Some("node"));
        assert_eq!(targets[0].call_id.as_deref(), Some("call"));
        assert_eq!(targets[0].group_part.as_deref(), Some("reasoning"));
        assert_eq!(targets[0].group_key.as_deref(), Some("group"));
        assert_eq!(targets[0].turn, Some(3));
        drop(targets);
        assert!(!picker.active());
    }

    #[test]
    fn rejected_matches_stay_active_escape_cancels_and_non_primary_clicks_are_ignored() {
        let fixture = fixture();
        let root = fixture.root.clone();
        let scene = TestScene {
            hit: fixture.hit.clone(),
        };
        let cancellations = Arc::new(Mutex::new(0usize));
        let cancelled = {
            let cancellations = cancellations.clone();
            move || *cancellations.lock().expect("cancellations") += 1
        };
        let mut picker = InspectorChatPicker::new(
            move || Some(root.clone()),
            fixture.owner.clone(),
            |_| false,
            cancelled,
            || {},
        );
        assert!(picker.start(&scene));
        picker.click(&scene, 30.0, 40.0, 1);
        assert!(picker.active());
        picker.click(&scene, 30.0, 40.0, 0);
        assert!(picker.active());
        picker.key_down("Enter");
        assert!(picker.active());
        picker.key_down("Escape");
        assert!(!picker.active());
        assert_eq!(*cancellations.lock().expect("cancellations"), 1);
    }

    #[test]
    fn forwards_line_wheel_units_to_the_first_available_scrollport() {
        let fixture = fixture();
        let root = fixture.root.clone();
        let scene = TestScene {
            hit: fixture.hit.clone(),
        };
        let mut picker = InspectorChatPicker::new(
            move || Some(root.clone()),
            fixture.owner.clone(),
            |_| false,
            || {},
            || {},
        );
        assert!(picker.start(&scene));
        picker.wheel(&scene, 30.0, 40.0, 0.0, 2.0, WheelDeltaMode::Line);
        assert_eq!(
            fixture
                .scroller
                .0
                .scrolls
                .lock()
                .expect("scrolls")
                .as_slice(),
            &[(40.0, 0.0)]
        );
        *fixture.scroller.0.scroll_top.write().expect("scroll top") = 0.0;
        picker.wheel(&scene, 30.0, 40.0, 0.0, -10.0, WheelDeltaMode::Pixel);
        assert_eq!(fixture.scroller.0.scrolls.lock().expect("scrolls").len(), 1);
    }
}
