//! Platform-neutral semantic render tree for the statistics table.
//!
//! The TypeScript oracle returns React elements. The native rewrite must not
//! embed React, so row construction first produces this lossless semantic tree:
//! tags, logical CSS-module classes, accessibility attributes, copy, ordering,
//! and user actions. `view.rs` lowers the same tree to GPUI, while tests can
//! inspect behavior without a windowing runtime.

use super::model::{ContextMode, StepViewPatch};

/// Semantic element tag corresponding to the oracle's HTML structure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiTag {
    Fragment,
    Div,
    Span,
    Pre,
    Button,
    Tr,
    Td,
    Img,
    Section,
    /// Shared Markdown primitive; GPUI lowers it to native markdown/text.
    Markdown,
    /// Shared hover-card primitive. Children are `[anchor, content]`.
    HoverCard,
    /// Shared image-lightbox primitive.
    ImageLightbox,
}

/// User intent carried by an interactive semantic node.
#[derive(Clone, Debug, PartialEq)]
pub enum UiAction {
    ToggleTurn {
        turn: u64,
    },
    ToggleStepDetail {
        turn: u64,
        step: u64,
    },
    StepControl {
        turn: u64,
        patch: StepViewPatch,
    },
    ToggleRaw {
        turn: u64,
        step: u64,
        call_id: String,
    },
    Copy {
        key: String,
        value: String,
    },
    OpenImage {
        attachment_id: String,
        index: usize,
        count: usize,
    },
    RetryImage {
        attachment_id: String,
    },
    CloseLightbox,
    /// Expand or collapse every turn through the table-level mode state.
    ToggleAllTurns,
    /// Toggle the full/window totals footer.
    SetShowTotals(bool),
    /// Toggle synthetic event and compaction rows.
    SetShowEvents(bool),
    /// Toggle per-step context deltas.
    SetShowContextDelta(bool),
    /// Select final-prompt or cumulative context accounting.
    SetContextMode(ContextMode),
    /// Request one older history page.
    LoadOlder,
    Activate,
}

/// One semantic element. Logical class names intentionally keep the CSS-module
/// names from the oracle (`code`, `diffAdd`, ...) so the native theme adapter
/// can be checked against `stats.module.css` without string obfuscation.
#[derive(Clone, Debug, PartialEq)]
pub struct UiElement {
    pub tag: UiTag,
    pub key: Option<String>,
    pub classes: Vec<String>,
    pub title: Option<String>,
    pub aria_label: Option<String>,
    pub aria_expanded: Option<bool>,
    pub aria_pressed: Option<bool>,
    pub role: Option<String>,
    pub data: Vec<(String, String)>,
    pub col_span: Option<usize>,
    pub disabled: bool,
    pub flex_grow: Option<f64>,
    pub width_percent: Option<i64>,
    pub src: Option<String>,
    pub alt: Option<String>,
    pub action: Option<UiAction>,
    /// Oracle handlers call `stopPropagation`; native hit handling must not also
    /// invoke an enclosing row toggle when this is true.
    pub stop_propagation: bool,
    pub children: Vec<UiNode>,
}

impl UiElement {
    pub fn new(tag: UiTag) -> Self {
        Self {
            tag,
            key: None,
            classes: Vec::new(),
            title: None,
            aria_label: None,
            aria_expanded: None,
            aria_pressed: None,
            role: None,
            data: Vec::new(),
            col_span: None,
            disabled: false,
            flex_grow: None,
            width_percent: None,
            src: None,
            alt: None,
            action: None,
            stop_propagation: false,
            children: Vec::new(),
        }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn class(mut self, class: impl Into<String>) -> Self {
        self.classes.push(class.into());
        self
    }

    pub fn classes(mut self, classes: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.classes.extend(classes.into_iter().map(Into::into));
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn maybe_title(mut self, title: Option<String>) -> Self {
        self.title = title;
        self
    }

    pub fn aria_label(mut self, label: impl Into<String>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn aria_expanded(mut self, expanded: bool) -> Self {
        self.aria_expanded = Some(expanded);
        self
    }

    pub fn aria_pressed(mut self, pressed: bool) -> Self {
        self.aria_pressed = Some(pressed);
        self
    }

    pub fn role(mut self, role: impl Into<String>) -> Self {
        self.role = Some(role.into());
        self
    }

    pub fn data(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.data.push((name.into(), value.into()));
        self
    }

    pub fn col_span(mut self, span: usize) -> Self {
        self.col_span = Some(span);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn flex_grow(mut self, grow: f64) -> Self {
        self.flex_grow = Some(grow);
        self
    }

    pub fn width_percent(mut self, percent: i64) -> Self {
        self.width_percent = Some(percent);
        self
    }

    pub fn src(mut self, src: impl Into<String>) -> Self {
        self.src = Some(src.into());
        self
    }

    pub fn alt(mut self, alt: impl Into<String>) -> Self {
        self.alt = Some(alt.into());
        self
    }

    pub fn action(mut self, action: UiAction) -> Self {
        self.action = Some(action);
        self
    }

    pub fn stop_propagation(mut self) -> Self {
        self.stop_propagation = true;
        self
    }

    pub fn child(mut self, child: UiNode) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = UiNode>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn text(self, text: impl Into<String>) -> Self {
        self.child(UiNode::text(text))
    }
}

/// One semantic node.
#[derive(Clone, Debug, PartialEq)]
pub enum UiNode {
    Text(String),
    Element(Box<UiElement>),
    Fragment(Vec<UiNode>),
}

impl UiNode {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    pub fn element(tag: UiTag) -> UiElement {
        UiElement::new(tag)
    }

    pub fn fragment(children: Vec<UiNode>) -> Self {
        Self::Fragment(children)
    }

    pub fn el(tag: UiTag, classes: &[&str], children: Vec<UiNode>) -> Self {
        Self::Element(Box::new(
            UiElement::new(tag)
                .classes(classes.iter().copied())
                .children(children),
        ))
    }

    /// Concatenate all user-visible text, primarily for semantic tests.
    pub fn plain_text(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Element(element) => element.children.iter().map(Self::plain_text).collect(),
            Self::Fragment(children) => children.iter().map(Self::plain_text).collect(),
        }
    }

    /// Visit every element in depth-first render order.
    pub fn visit_elements<'a>(&'a self, out: &mut Vec<&'a UiElement>) {
        match self {
            Self::Text(_) => {}
            Self::Element(element) => {
                out.push(element);
                for child in &element.children {
                    child.visit_elements(out);
                }
            }
            Self::Fragment(children) => {
                for child in children {
                    child.visit_elements(out);
                }
            }
        }
    }
}

impl From<UiElement> for UiNode {
    fn from(element: UiElement) -> Self {
        Self::Element(Box::new(element))
    }
}

impl From<String> for UiNode {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for UiNode {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

/// Collect elements in depth-first render order.
pub fn elements_of(node: &UiNode) -> Vec<&UiElement> {
    let mut out = Vec::new();
    node.visit_elements(&mut out);
    out
}
