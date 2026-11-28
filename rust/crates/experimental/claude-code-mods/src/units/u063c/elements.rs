//! Claude Code's `Box`, `Text`, and `Button` element vocabulary and tree utilities.

use std::collections::BTreeMap;
use std::sync::Arc;

use dsh_prelude::serde_json::Value;

use super::types::{SerializedElement, SerializedElementKind, SerializedNode};

pub type UiProps = BTreeMap<String, Value>;
pub type UiAction = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiElementKind {
    Box,
    Text,
    Button,
}

impl UiElementKind {
    fn serialized(self) -> SerializedElementKind {
        match self {
            Self::Box => SerializedElementKind::Box,
            Self::Text => SerializedElementKind::Text,
            Self::Button => SerializedElementKind::Button,
        }
    }
}

/// One element a constructor returns. `props` contains only serializable
/// scalar/layout data; children and the host-held press callback are explicit.
#[derive(Clone)]
pub struct UiElement {
    pub kind: UiElementKind,
    pub props: UiProps,
    pub children: Option<Box<UiNode>>,
    pub on_press: Option<UiAction>,
}

impl std::fmt::Debug for UiElement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiElement")
            .field("kind", &self.kind)
            .field("props", &self.props)
            .field("children", &self.children)
            .field("on_press", &self.on_press.as_ref().map(|_| "<callback>"))
            .finish()
    }
}

impl UiElement {
    pub fn new(kind: UiElementKind, props: UiProps, children: UiNode) -> Self {
        Self {
            kind,
            props,
            children: Some(Box::new(children)),
            on_press: None,
        }
    }

    pub fn button(label: impl Into<String>, props: UiProps, on_press: Option<UiAction>) -> Self {
        let mut props = props;
        props.insert("label".into(), Value::String(label.into()));
        Self {
            kind: UiElementKind::Button,
            props,
            children: None,
            on_press,
        }
    }
}

/// What a `ui.render` hook returns: an element, text, nothing, or a list.
#[derive(Clone, Debug)]
pub enum UiNode {
    Element(Box<UiElement>),
    Text(String),
    Number(f64),
    List(Vec<UiNode>),
    /// JavaScript `null`, `undefined`, and `false`, all of which draw nothing.
    Empty,
}

impl UiNode {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    pub fn element(element: UiElement) -> Self {
        Self::Element(Box::new(element))
    }

    pub fn list(nodes: impl IntoIterator<Item = UiNode>) -> Self {
        Self::List(nodes.into_iter().collect())
    }
}

impl From<UiElement> for UiNode {
    fn from(value: UiElement) -> Self {
        Self::element(value)
    }
}

impl From<&str> for UiNode {
    fn from(value: &str) -> Self {
        Self::text(value)
    }
}

impl From<String> for UiNode {
    fn from(value: String) -> Self {
        Self::text(value)
    }
}

/// `Box` props this host lays out; a `None` prop is one a mod left out.
#[derive(Clone, Debug, Default)]
pub struct BoxProps {
    pub flex_direction: Option<FlexDirection>,
    pub padding_x: Option<f64>,
    pub padding_y: Option<f64>,
    pub padding: Option<f64>,
    pub gap: Option<f64>,
    pub border: Option<BoxBorder>,
    pub border_color: Option<String>,
    pub children: Option<UiNode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexDirection {
    Row,
    Column,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BoxBorder {
    Enabled(bool),
    Style(String),
}

/// `Text` props this host styles.
#[derive(Clone, Debug, Default)]
pub struct TextProps {
    pub color: Option<String>,
    pub bold: Option<bool>,
    pub dim_color: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub children: Option<UiNode>,
}

/// `Button` props: a label, an optional hotkey hint, and the callback a press runs on the host.
pub struct ButtonProps {
    pub label: String,
    pub hotkey: Option<String>,
    pub disabled: Option<bool>,
    pub on_press: Option<UiAction>,
}

/// The constructors `$.ui.resolve(e)` returns.
#[derive(Clone, Copy, Debug, Default)]
pub struct UiElements;

impl UiElements {
    pub fn r#box(&self, props: BoxProps) -> UiElement {
        let mut values = UiProps::new();
        if let Some(value) = props.flex_direction {
            values.insert(
                "flexDirection".into(),
                Value::String(match value {
                    FlexDirection::Row => "row".into(),
                    FlexDirection::Column => "column".into(),
                }),
            );
        }
        for (name, value) in [
            ("paddingX", props.padding_x),
            ("paddingY", props.padding_y),
            ("padding", props.padding),
            ("gap", props.gap),
        ] {
            if let Some(value) = value {
                values.insert(name.into(), Value::from(value));
            }
        }
        if let Some(border) = props.border {
            values.insert(
                "border".into(),
                match border {
                    BoxBorder::Enabled(value) => Value::Bool(value),
                    BoxBorder::Style(value) => Value::String(value),
                },
            );
        }
        if let Some(value) = props.border_color {
            values.insert("borderColor".into(), Value::String(value));
        }
        UiElement::new(
            UiElementKind::Box,
            values,
            props.children.unwrap_or(UiNode::Empty),
        )
    }

    pub fn text(&self, props: TextProps) -> UiElement {
        let mut values = UiProps::new();
        if let Some(value) = props.color {
            values.insert("color".into(), Value::String(value));
        }
        for (name, value) in [
            ("bold", props.bold),
            ("dimColor", props.dim_color),
            ("italic", props.italic),
            ("underline", props.underline),
        ] {
            if let Some(value) = value {
                values.insert(name.into(), Value::Bool(value));
            }
        }
        UiElement::new(
            UiElementKind::Text,
            values,
            props.children.unwrap_or(UiNode::Empty),
        )
    }

    pub fn button(&self, props: ButtonProps) -> UiElement {
        let mut values = UiProps::new();
        if let Some(value) = props.hotkey {
            values.insert("hotkey".into(), Value::String(value));
        }
        if let Some(value) = props.disabled {
            values.insert("disabled".into(), Value::Bool(value));
        }
        UiElement::button(props.label, values, props.on_press)
    }
}

/// The element constructors for one render.
pub fn ui_elements() -> UiElements {
    UiElements
}

enum FlatNode<'a> {
    Element(&'a UiElement),
    Text(String),
}

fn flatten_into<'a>(node: &'a UiNode, output: &mut Vec<FlatNode<'a>>) {
    match node {
        UiNode::Empty => {}
        UiNode::Text(text) => {
            if !text.is_empty() {
                output.push(FlatNode::Text(text.clone()));
            }
        }
        UiNode::Number(number) => output.push(FlatNode::Text(number.to_string())),
        UiNode::Element(element) => output.push(FlatNode::Element(element)),
        UiNode::List(nodes) => {
            for child in nodes {
                flatten_into(child, output);
            }
        }
    }
}

fn flatten(node: &UiNode) -> Vec<FlatNode<'_>> {
    let mut output = Vec::new();
    flatten_into(node, &mut output);
    output
}

/// Check a `ui.render` answer against the vocabulary.
///
/// Rust's typed tree cannot contain the JavaScript non-node categories; the
/// exact Claude Code checks that remain at this boundary are Button labels and
/// recursive child validation.
pub fn tree_problem(node: &UiNode) -> Option<String> {
    for child in flatten(node) {
        let FlatNode::Element(element) = child else {
            continue;
        };
        if element.kind == UiElementKind::Button {
            if !element.props.get("label").and_then(Value::as_str).is_some() {
                return Some("a Button needs a string label".into());
            }
            continue;
        }
        if let Some(children) = &element.children {
            if let Some(problem) = tree_problem(children) {
                return Some(problem);
            }
        }
    }
    None
}

/// What a serialized tree may carry per prop: scalars only, excluding children and onPress.
fn scalar_props(props: &UiProps) -> BTreeMap<String, Value> {
    props
        .iter()
        .filter(|(name, value)| {
            name.as_str() != "children"
                && name.as_str() != "onPress"
                && (value.is_string() || value.is_number() || value.is_boolean())
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

fn serialize_element(
    element: &UiElement,
    hold_action: &mut dyn FnMut(UiAction) -> String,
) -> SerializedElement {
    let action_id = if element.kind == UiElementKind::Button {
        element
            .on_press
            .clone()
            .map(|callback| hold_action(callback))
    } else {
        None
    };
    let children = element
        .children
        .as_deref()
        .map(|node| serialize_tree_dyn(node, hold_action))
        .unwrap_or_default();
    SerializedElement {
        kind: element.kind.serialized(),
        props: scalar_props(&element.props),
        children,
        action_id,
    }
}

/// Serialize a validated tree for a client: scalars kept, children flattened,
/// each `onPress` replaced by the id `hold_action` returns for it.
pub fn serialize_tree(
    node: &UiNode,
    mut hold_action: impl FnMut(UiAction) -> String,
) -> Vec<SerializedNode> {
    serialize_tree_dyn(node, &mut hold_action)
}

fn serialize_tree_dyn(
    node: &UiNode,
    hold_action: &mut dyn FnMut(UiAction) -> String,
) -> Vec<SerializedNode> {
    flatten(node)
        .into_iter()
        .map(|child| match child {
            FlatNode::Text(text) => SerializedNode::Text(text),
            FlatNode::Element(element) => {
                SerializedNode::Element(Box::new(serialize_element(element, &mut *hold_action)))
            }
        })
        .collect()
}

fn element_text(element: &UiElement) -> String {
    if element.kind == UiElementKind::Button {
        return element
            .props
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
    }
    element
        .children
        .as_deref()
        .map(render_text_flat)
        .unwrap_or_default()
}

fn render_text_flat(node: &UiNode) -> String {
    flatten(node)
        .into_iter()
        .map(|child| match child {
            FlatNode::Text(text) => text,
            FlatNode::Element(element) => element_text(element),
        })
        .collect::<Vec<_>>()
        .join("")
}

/// The plain text a tree draws, one line per top-level node.
pub fn render_text(node: &UiNode) -> String {
    flatten(node)
        .into_iter()
        .map(|child| match child {
            FlatNode::Text(text) => text,
            FlatNode::Element(element) => element_text(element),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Clone, Debug)]
pub enum TextPattern {
    Substring(String),
    Regex(regex::Regex),
}

impl TextPattern {
    fn matches(&self, actual: &str) -> bool {
        match self {
            Self::Substring(expected) => actual.contains(expected),
            Self::Regex(regex) => regex.is_match(actual),
        }
    }
}

impl From<&str> for TextPattern {
    fn from(value: &str) -> Self {
        Self::Substring(value.into())
    }
}

impl From<String> for TextPattern {
    fn from(value: String) -> Self {
        Self::Substring(value)
    }
}

impl From<regex::Regex> for TextPattern {
    fn from(value: regex::Regex) -> Self {
        Self::Regex(value)
    }
}

/// What a tree search matches on. An empty pattern matches every element.
#[derive(Clone, Debug, Default)]
pub struct TreePattern {
    pub kind: Option<UiElementKind>,
    /// Text drawn by the element, including descendants.
    pub text: Option<TextPattern>,
    /// A Button's label.
    pub label: Option<TextPattern>,
}

fn visit_elements<'a>(node: &'a UiNode, pattern: &TreePattern, found: &mut Vec<&'a UiElement>) {
    for child in flatten(node) {
        let FlatNode::Element(element) = child else {
            continue;
        };
        let matches_type = pattern.kind.is_none_or(|kind| element.kind == kind);
        let text = element_text(element);
        let matches_text = pattern
            .text
            .as_ref()
            .is_none_or(|expected| expected.matches(&text));
        let matches_label = pattern.label.as_ref().is_none_or(|expected| {
            element.kind == UiElementKind::Button
                && expected.matches(
                    element
                        .props
                        .get("label")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                )
        });
        if matches_type && matches_text && matches_label {
            found.push(element);
        }
        if element.kind != UiElementKind::Button {
            if let Some(children) = &element.children {
                visit_elements(children, pattern, found);
            }
        }
    }
}

/// Every element of a tree matching a pattern, in drawing order.
pub fn find_all<'a>(node: &'a UiNode, pattern: &TreePattern) -> Vec<&'a UiElement> {
    let mut found = Vec::new();
    visit_elements(node, pattern, &mut found);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn sample() -> UiNode {
        let mut box_props = UiProps::new();
        box_props.insert("gap".into(), json!(1));
        UiNode::list([
            UiNode::element(UiElement::new(
                UiElementKind::Box,
                box_props,
                UiNode::list([
                    UiNode::element(UiElement::new(
                        UiElementKind::Text,
                        UiProps::new(),
                        UiNode::text("hello"),
                    )),
                    UiNode::element(UiElement::button("Go", UiProps::new(), None)),
                ]),
            )),
            UiNode::text("tail"),
        ])
    }

    #[test]
    fn serialization_nests_children_and_scalars() {
        let tree = sample();
        assert_eq!(tree_problem(&tree), None);
        let serialized = serialize_tree(&tree, |_| "a0".into());
        let SerializedNode::Element(root) = &serialized[0] else {
            panic!("expected element")
        };
        assert_eq!(root.kind, SerializedElementKind::Box);
        assert_eq!(root.children.len(), 2);
        assert_eq!(serialized[1], SerializedNode::Text("tail".into()));
    }

    #[test]
    fn text_and_search_follow_drawing_order() {
        let tree = sample();
        assert_eq!(render_text(&tree), "helloGo\ntail");
        let all = find_all(
            &tree,
            &TreePattern {
                kind: Some(UiElementKind::Button),
                text: None,
                label: Some("G".into()),
            },
        );
        assert_eq!(all.len(), 1);
    }
}
