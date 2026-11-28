//! Native hit-test and geometry facade replacing the browser DOM queries.
//!
//! The TypeScript Inspector deliberately used Chat/Slot marker attributes instead of
//! rendered text. GPUI has no DOM, so the Chat integration publishes an equivalent
//! immutable hit/layout tree through this narrow trait. All matching, clipping, and
//! fallback ordering logic below is the exact port; only tree construction is owned
//! by the future Chat render adapter.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use super::reveal_target::InspectorChatTarget;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SceneRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl SceneRect {
    pub fn right(&self) -> f64 {
        self.left + self.width
    }

    pub fn bottom(&self) -> f64 {
        self.top + self.height
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SceneSize {
    pub width: f64,
    pub height: f64,
}

/// One element in the native Chat hit/layout tree.
pub trait InspectorChatElement: Clone + Eq + Hash {
    fn parent(&self) -> Option<Self>;
    fn children(&self) -> Vec<Self>;
    fn attr(&self, name: &str) -> Option<String>;
    fn connected(&self) -> bool;
    fn display_style(&self) -> String;
    fn visibility_style(&self) -> String;
    fn bounds(&self) -> SceneRect;

    fn contains(&self, descendant: &Self) -> bool {
        let mut current = Some(descendant.clone());
        while let Some(element) = current {
            if element == *self {
                return true;
            }
            current = element.parent();
        }
        false
    }

    fn has_attr(&self, name: &str) -> bool {
        self.attr(name).is_some()
    }
}

/// Scene-level queries owned by the native Chat adapter.
pub trait InspectorChatScene<E: InspectorChatElement> {
    /// Elements matching the exact descendant chain
    /// `[data-slot="main.conversation"] [data-slot="conversation.view"] [data-chat-flow]`.
    fn main_chat_flow_candidates(&self) -> Vec<E>;
    /// Elements at a point in hit-test order, including any Inspector overlay elements.
    fn elements_from_point(&self, x: f64, y: f64) -> Vec<E>;
    fn viewport(&self) -> SceneSize;
}

fn closest<E: InspectorChatElement>(element: &E, predicate: impl Fn(&E) -> bool) -> Option<E> {
    let mut current = Some(element.clone());
    while let Some(candidate) = current {
        if predicate(&candidate) {
            return Some(candidate);
        }
        current = candidate.parent();
    }
    None
}

fn descendants<E: InspectorChatElement>(root: &E) -> Vec<E> {
    let mut result = Vec::new();
    fn walk<E: InspectorChatElement>(element: &E, output: &mut Vec<E>) {
        for child in element.children() {
            output.push(child.clone());
            walk(&child, output);
        }
    }
    walk(root, &mut result);
    result
}

fn hidden_ancestor<E: InspectorChatElement>(element: &E) -> Option<E> {
    closest(element, |candidate| candidate.has_attr("hidden"))
}

fn sidebar_or_process<E: InspectorChatElement>(element: &E) -> Option<E> {
    closest(element, |candidate| {
        candidate.has_attr("data-sidebar-right-session")
            || candidate.has_attr("data-step-process-body")
    })
}

fn conversation_view<E: InspectorChatElement>(element: &E) -> Option<E> {
    closest(element, |candidate| {
        candidate.attr("data-slot").as_deref() == Some("conversation.view")
    })
}

/// Check an existing element's mounted and ancestor visibility without revealing it.
pub fn displayed<E: InspectorChatElement>(element: &E) -> bool {
    if !element.connected() || hidden_ancestor(element).is_some() {
        return false;
    }
    let mut current = Some(element.clone());
    while let Some(parent) = current {
        if parent.display_style() == "none" || parent.visibility_style() == "hidden" {
            return false;
        }
        current = parent.parent();
    }
    true
}

/// Find the displayed main Chat's outer flow column without entering a Sidebar or nested View.
pub fn main_chat_root<E, S>(scene: &S) -> Option<E>
where
    E: InspectorChatElement,
    S: InspectorChatScene<E> + ?Sized,
{
    scene
        .main_chat_flow_candidates()
        .into_iter()
        .find(|element| sidebar_or_process(element).is_none() && displayed(element))
}

/// Restrict a hit-test match to the selected Chat column and its own Conversation View.
pub fn in_chat<E: InspectorChatElement>(element: &E, root: &E) -> bool {
    root.contains(element)
        && closest(element, |candidate| {
            candidate.has_attr("data-sidebar-right-session")
        })
        .is_none()
        && conversation_view(element) == conversation_view(root)
}

/// Enumerate exact and approximate occurrences without changing their display state.
/// Returned candidates preserve the browser Set insertion semantics required by the oracle.
pub fn find_chat_targets<E: InspectorChatElement>(
    root: &E,
    targets: &[InspectorChatTarget],
) -> Vec<E> {
    let fields = [
        ("chatCallId", "data-chat-call-id"),
        ("chatNodeKey", "data-chat-node-key"),
        ("chatGroupKey", "data-chat-group-key"),
        ("chatTurn", "data-chat-turn"),
    ];
    let mut indexed: HashMap<&'static str, HashMap<String, Vec<E>>> = HashMap::new();
    for (field, _) in fields {
        indexed.insert(field, HashMap::new());
    }
    for element in descendants(root) {
        let has_marker = fields
            .iter()
            .any(|(_, attribute)| element.has_attr(attribute));
        if !has_marker || !in_chat(&element, root) {
            continue;
        }
        for (field, attribute) in fields {
            if let Some(value) = element.attr(attribute) {
                indexed
                    .get_mut(field)
                    .expect("field index initialized")
                    .entry(value)
                    .or_default()
                    .push(element.clone());
            }
        }
    }

    let mut found: Vec<E> = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |field: &'static str, value: Option<String>, part: Option<&str>| {
        let Some(value) = value else {
            return;
        };
        let Some(elements) = indexed.get(field).and_then(|values| values.get(&value)) else {
            return;
        };
        for element in elements {
            if part.is_none_or(|part| element.attr("data-chat-group-part").as_deref() == Some(part))
                && seen.insert(element.clone())
            {
                found.push(element.clone());
            }
        }
    };

    let mut turns = HashSet::new();
    let preferred_turn = targets.iter().find_map(|target| target.turn);
    let mut preferred_turn_added = false;
    for (index, target) in targets.iter().enumerate() {
        if index > 0
            && preferred_turn.is_some()
            && target.turn != preferred_turn
            && !preferred_turn_added
        {
            add(
                "chatTurn",
                preferred_turn.map(|turn| turn.to_string()),
                None,
            );
            preferred_turn_added = true;
        }
        add("chatCallId", target.call_id.clone(), None);
        add(
            "chatNodeKey",
            target.node_key.clone(),
            target.group_part.as_deref(),
        );
        add("chatNodeKey", target.node_key.clone(), None);
        add("chatCallId", target.root_call_id.clone(), None);
        add("chatGroupKey", target.group_key.clone(), None);
        if let Some(turn) = target.turn {
            turns.insert(turn);
        }
    }
    for turn in turns {
        if !preferred_turn_added || Some(turn) != preferred_turn {
            add("chatTurn", Some(turn.to_string()), None);
        }
    }
    found
}

/// Intersect a Chat box with its scrollports and the transcript area above the composer.
pub fn visible_chat_rect<E: InspectorChatElement>(
    element: &E,
    viewport: SceneSize,
) -> Option<SceneRect> {
    let rect = element.bounds();
    let mut left = 0.0_f64.max(rect.left);
    let mut right = viewport.width.min(rect.right());
    let mut top = 0.0_f64.max(rect.top);
    let mut bottom = viewport.height.min(rect.bottom());
    let mut current = element.parent();
    while let Some(parent) = current {
        let scrollport = parent.has_attr("data-conversation-scroll")
            || parent.has_attr("data-step-process-body");
        if scrollport {
            let bounds = parent.bounds();
            left = left.max(bounds.left);
            right = right.min(bounds.right());
            top = top.max(bounds.top);
            bottom = bottom.min(bounds.bottom());
            if parent.has_attr("data-conversation-scroll") {
                if let Some(composer) = parent
                    .children()
                    .into_iter()
                    .find(|child| child.has_attr("data-composer-seat"))
                {
                    let composer = composer.bounds();
                    if composer.height > 0.0 {
                        bottom = bottom.min(composer.top);
                    }
                }
            }
        }
        current = parent.parent();
    }
    if bottom <= top || right <= left {
        None
    } else {
        Some(SceneRect {
            left,
            top,
            width: right - left,
            height: bottom - top,
        })
    }
}

/// Compute the fixed overlay placement without changing the Chat content box.
pub fn place_chat_highlight<E: InspectorChatElement>(
    element: &E,
    viewport: SceneSize,
) -> Option<SceneRect> {
    visible_chat_rect(element, viewport)
}

/// Match tool-call boxes and Node parts before Group or Turn containers; never compare rendered text.
pub fn match_chat_element<E: InspectorChatElement>(
    element: &E,
    root: &E,
) -> Option<(E, super::reveal_target::InspectorPickTarget)> {
    if !in_chat(element, root) || !displayed(root) || hidden_ancestor(element).is_some() {
        return None;
    }
    let closest_displayed = |attribute: &str| {
        closest(element, |candidate| candidate.has_attr(attribute))
            .and_then(|found| (in_chat(&found, root) && displayed(&found)).then_some(found))
    };
    let node = closest_displayed("data-chat-node-key");
    let call = closest_displayed("data-chat-call-id");
    let group = closest_displayed("data-chat-group-key");
    let turn_element = closest_displayed("data-chat-turn");
    let selected = call
        .clone()
        .or(node.clone())
        .or(group.clone())
        .or(turn_element.clone())?;

    let turn = turn_element
        .as_ref()
        .and_then(|element| element.attr("data-chat-turn"))
        .filter(|value| !value.is_empty())
        .and_then(|value| value.parse::<u64>().ok());
    let mut target = super::reveal_target::InspectorPickTarget::default();
    if let Some(node) = node {
        target.node_key = node.attr("data-chat-node-key");
        target.group_part = node.attr("data-chat-group-part");
        target.node_kind = node.attr("data-chat-flow-kind");
    }
    if let Some(call) = call {
        target.call_id = call.attr("data-chat-call-id");
    }
    if let Some(group) = group {
        target.group_key = group.attr("data-chat-group-key");
    }
    target.turn = turn;
    Some((selected, target))
}

/// Prefer an exact Node part, then its Node, Group, Step, or Turn table row.
pub fn match_chat_node_row(
    target: &super::reveal_target::InspectorPickTarget,
    rows: &[(String, InspectorChatTarget)],
) -> Option<String> {
    if let Some(node_key) = &target.node_key {
        let nodes: Vec<_> = rows
            .iter()
            .filter(|(_, row)| row.node_key.as_ref() == Some(node_key))
            .collect();
        if let Some((key, _)) = nodes
            .iter()
            .find(|(_, row)| row.group_part == target.group_part)
            .or_else(|| nodes.first())
        {
            return Some((*key).clone());
        }
    }
    if let Some(group_key) = &target.group_key {
        if let Some((key, _)) = rows
            .iter()
            .find(|(_, row)| row.group_key.as_ref() == Some(group_key) && row.node_key.is_none())
        {
            return Some(key.clone());
        }
    }
    let turn_number = target.turn?;
    let turn_rows: Vec<_> = rows
        .iter()
        .filter(|(_, row)| row.turn == Some(turn_number))
        .collect();
    if target.step.is_none() {
        return turn_rows.first().map(|(key, _)| (*key).clone());
    }
    turn_rows
        .iter()
        .find(|(_, row)| row.step == target.step)
        .or_else(|| turn_rows.first())
        .map(|(key, _)| (*key).clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, RwLock};

    #[derive(Debug)]
    struct TestInner {
        parent: RwLock<Option<TestElement>>,
        children: RwLock<Vec<TestElement>>,
        attrs: HashMap<String, String>,
        bounds: SceneRect,
        connected: bool,
        display: String,
        visibility: String,
    }

    #[derive(Clone, Debug)]
    struct TestElement(Arc<TestInner>);

    impl TestElement {
        fn new(attrs: &[(&str, &str)]) -> Self {
            Self(Arc::new(TestInner {
                parent: RwLock::new(None),
                children: RwLock::new(Vec::new()),
                attrs: attrs
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                    .collect(),
                bounds: SceneRect {
                    left: 0.0,
                    top: 0.0,
                    width: 100.0,
                    height: 20.0,
                },
                connected: true,
                display: "block".into(),
                visibility: "visible".into(),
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

    impl PartialEq for TestElement {
        fn eq(&self, other: &Self) -> bool {
            Arc::ptr_eq(&self.0, &other.0)
        }
    }
    impl Eq for TestElement {}
    impl std::hash::Hash for TestElement {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            Arc::as_ptr(&self.0).hash(state)
        }
    }

    impl InspectorChatElement for TestElement {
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
            self.0.connected
        }
        fn display_style(&self) -> String {
            self.0.display.clone()
        }
        fn visibility_style(&self) -> String {
            self.0.visibility.clone()
        }
        fn bounds(&self) -> SceneRect {
            self.0.bounds
        }
    }

    #[test]
    fn finds_tool_group_and_turn_fallbacks() {
        let root = TestElement::new(&[("data-slot", "conversation.view")]);
        let call = root.child(&TestElement::new(&[("data-chat-call-id", "root-call")]));
        let group = root.child(&TestElement::new(&[("data-chat-group-key", "group")]));
        let turn = root.child(&TestElement::new(&[("data-chat-turn", "2")]));
        assert_eq!(
            find_chat_targets(
                &root,
                &[InspectorChatTarget {
                    node_key: Some("removed".into()),
                    root_call_id: Some("root-call".into()),
                    ..Default::default()
                }]
            ),
            vec![call]
        );
        assert_eq!(
            find_chat_targets(
                &root,
                &[InspectorChatTarget {
                    group_key: Some("group".into()),
                    ..Default::default()
                }]
            ),
            vec![group]
        );
        assert_eq!(
            find_chat_targets(
                &root,
                &[InspectorChatTarget {
                    turn: Some(2),
                    ..Default::default()
                }]
            ),
            vec![turn.clone()]
        );
        assert_eq!(
            match_chat_element(&turn, &root).map(|(_, target)| target.turn),
            Some(Some(2))
        );
    }

    #[test]
    fn keeps_nearby_nodes_ahead_of_turn_headers_and_excludes_nested_views() {
        let root = TestElement::new(&[("data-slot", "conversation.view")]);
        let header = root.child(&TestElement::new(&[("data-chat-turn", "1")]));
        let near = root.child(&TestElement::new(&[
            ("data-chat-node-key", "near"),
            ("data-chat-turn", "1"),
        ]));
        let other = root.child(&TestElement::new(&[
            ("data-chat-node-key", "other"),
            ("data-chat-turn", "2"),
        ]));
        let nested = root.child(&TestElement::new(&[("data-slot", "conversation.view")]));
        nested.child(&TestElement::new(&[
            ("data-chat-node-key", "near"),
            ("data-chat-turn", "1"),
        ]));
        let found = find_chat_targets(
            &root,
            &[
                InspectorChatTarget {
                    node_key: Some("absent".into()),
                    turn: Some(1),
                    ..Default::default()
                },
                InspectorChatTarget {
                    node_key: Some("near".into()),
                    turn: Some(1),
                    ..Default::default()
                },
                InspectorChatTarget {
                    node_key: Some("near".into()),
                    turn: Some(1),
                    ..Default::default()
                },
                InspectorChatTarget {
                    node_key: Some("other".into()),
                    turn: Some(2),
                    ..Default::default()
                },
            ],
        );
        assert_eq!(found, vec![near, header, other]);
    }
    #[test]
    fn row_matching_prefers_exact_part_then_node_group_step_and_turn() {
        let rows = vec![
            (
                "group-row".to_owned(),
                InspectorChatTarget {
                    group_key: Some("group".into()),
                    ..Default::default()
                },
            ),
            (
                "answer-row".to_owned(),
                InspectorChatTarget {
                    node_key: Some("node".into()),
                    group_part: Some("response".into()),
                    turn: Some(3),
                    step: Some(1),
                    ..Default::default()
                },
            ),
            (
                "reasoning-row".to_owned(),
                InspectorChatTarget {
                    node_key: Some("node".into()),
                    group_part: Some("reasoning".into()),
                    turn: Some(3),
                    step: Some(1),
                    ..Default::default()
                },
            ),
            (
                "next-step".to_owned(),
                InspectorChatTarget {
                    node_key: Some("next".into()),
                    turn: Some(3),
                    step: Some(2),
                    ..Default::default()
                },
            ),
        ];
        assert_eq!(
            match_chat_node_row(
                &super::super::reveal_target::InspectorPickTarget {
                    node_key: Some("node".into()),
                    group_part: Some("reasoning".into()),
                    group_key: Some("group".into()),
                    ..Default::default()
                },
                &rows,
            ),
            Some("reasoning-row".into())
        );
        assert_eq!(
            match_chat_node_row(
                &super::super::reveal_target::InspectorPickTarget {
                    node_key: Some("node".into()),
                    ..Default::default()
                },
                &rows,
            ),
            Some("answer-row".into())
        );
        assert_eq!(
            match_chat_node_row(
                &super::super::reveal_target::InspectorPickTarget {
                    group_key: Some("group".into()),
                    ..Default::default()
                },
                &rows,
            ),
            Some("group-row".into())
        );
        assert_eq!(
            match_chat_node_row(
                &super::super::reveal_target::InspectorPickTarget {
                    turn: Some(3),
                    step: Some(2),
                    ..Default::default()
                },
                &rows,
            ),
            Some("next-step".into())
        );
        assert_eq!(
            match_chat_node_row(
                &super::super::reveal_target::InspectorPickTarget {
                    turn: Some(3),
                    ..Default::default()
                },
                &rows,
            ),
            Some("answer-row".into())
        );
        assert_eq!(
            match_chat_node_row(
                &super::super::reveal_target::InspectorPickTarget {
                    turn: Some(4),
                    ..Default::default()
                },
                &rows,
            ),
            None
        );
    }
}
