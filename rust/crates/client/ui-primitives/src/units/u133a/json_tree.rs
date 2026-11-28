//! Read-only token-themed JSON inspector from `JsonTree.tsx`.
//!
//! JSON-compatible state and copy/path formatting are platform-neutral. The
//! GPUI adapter owns expansion, copy feedback, string wrapping, and row hover
//! presentation; it uses the exact stylesheet metrics transcribed in `u129a`.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, div,
    gpui::{
        AnyElement, ClipboardItem, Context, ElementId, FocusHandle, IntoElement, KeyDownEvent,
        MouseButton, Render, ScrollHandle, Timer, Window, prelude::*,
    },
    px,
};
use serde_json::Value;

use crate::units::u129a::styles::{JsonTreeColors, json_tree as geometry};
use crate::units::u133b::icons::{
    IconCheckOutlineRegular, IconCopyOutlineRegular, IconWrapLinesOutlineRegular,
};

pub const OBJECT_PREVIEW_LIMIT: usize = 4;
pub const ARRAY_PREVIEW_LIMIT: usize = 5;
pub const PREVIEW_DEPTH_LIMIT: usize = 2;
pub const COPY_FEEDBACK_MS: u64 = 1_500;

/// Display copy for the tree's copy affordance; owners pass localized labels.
#[derive(Clone)]
pub struct JsonTreeLabels {
    pub copy_value: String,
    pub copy_json: String,
    pub copy_path: String,
    pub copy_pretty_json: String,
    pub copy_compact_json: String,
    pub copied: String,
    pub copy_failed: String,
    pub collapse_node: String,
    pub expand_node: String,
    pub copy_button_title: Arc<dyn Fn(&str) -> String + Send + Sync>,
}

impl std::fmt::Debug for JsonTreeLabels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonTreeLabels")
            .field("copy_value", &self.copy_value)
            .field("copy_json", &self.copy_json)
            .field("copy_path", &self.copy_path)
            .field("copy_pretty_json", &self.copy_pretty_json)
            .field("copy_compact_json", &self.copy_compact_json)
            .field("copied", &self.copied)
            .field("copy_failed", &self.copy_failed)
            .field("collapse_node", &self.collapse_node)
            .field("expand_node", &self.expand_node)
            .finish_non_exhaustive()
    }
}

impl JsonTreeLabels {
    /// English fixture labels used by native smoke tests and fallback hosts.
    pub fn english() -> Self {
        Self {
            copy_value: "Copy value".into(),
            copy_json: "Copy JSON".into(),
            copy_path: "Copy path".into(),
            copy_pretty_json: "Copy pretty JSON".into(),
            copy_compact_json: "Copy compact JSON".into(),
            copied: "Copied".into(),
            copy_failed: "Copy failed".into(),
            collapse_node: "Collapse node".into(),
            expand_node: "Expand node".into(),
            copy_button_title: Arc::new(|action| format!("Copy: {action}")),
        }
    }
}

use super::menu::MenuEntry;

/// Menu entries for primitive rows.
pub fn value_copy_menu_items(labels: &JsonTreeLabels) -> Vec<MenuEntry> {
    vec![
        MenuEntry::item("value", labels.copy_value.clone()),
        MenuEntry::item("json", labels.copy_json.clone()),
        MenuEntry::item("path", labels.copy_path.clone()),
    ]
}

/// Menu entries for object/array rows.
pub fn object_copy_menu_items(labels: &JsonTreeLabels) -> Vec<MenuEntry> {
    vec![
        MenuEntry::item("prettyJson", labels.copy_pretty_json.clone()),
        MenuEntry::item("json", labels.copy_compact_json.clone()),
        MenuEntry::item("path", labels.copy_path.clone()),
    ]
}

/// One JSON path segment. Numbers are array indices; strings are object keys.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum JsonPathSegment {
    Index(usize),
    Key(String),
}

pub type JsonPath = Vec<JsonPathSegment>;

#[derive(Clone, Debug, PartialEq)]
pub struct RowTarget {
    pub path: JsonPath,
    pub value: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyMode {
    Json,
    Path,
    PrettyJson,
    Value,
}

impl CopyMode {
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "json" => Some(Self::Json),
            "path" => Some(Self::Path),
            "prettyJson" => Some(Self::PrettyJson),
            "value" => Some(Self::Value),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopyState {
    #[default]
    Idle,
    Copied,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CopySnapshot {
    pub id: String,
    pub target: RowTarget,
    pub state: CopyState,
    pub menu_open: bool,
}

type CopyListener = Rc<dyn Fn()>;

struct CopyStoreInner {
    current: Option<CopySnapshot>,
    listeners: HashMap<String, Vec<(usize, CopyListener)>>,
    next_listener: usize,
}

/// Notify only the old and new row actions; JSON values do not subscribe to hover state.
pub struct CopyStore {
    inner: Rc<RefCell<CopyStoreInner>>,
}

pub struct CopySubscription {
    store: Rc<RefCell<CopyStoreInner>>,
    id: String,
    token: usize,
}

impl Drop for CopySubscription {
    fn drop(&mut self) {
        if let Ok(mut inner) = self.store.try_borrow_mut() {
            if let Some(row) = inner.listeners.get_mut(&self.id) {
                row.retain(|(token, _)| *token != self.token);
                if row.is_empty() {
                    inner.listeners.remove(&self.id);
                }
            }
        }
    }
}

impl Default for CopyStore {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for CopyStore {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl CopyStore {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(CopyStoreInner {
                current: None,
                listeners: HashMap::new(),
                next_listener: 0,
            })),
        }
    }

    pub fn get(&self) -> Option<CopySnapshot> {
        self.inner.borrow().current.clone()
    }

    pub fn set(&self, next: Option<CopySnapshot>) {
        let listeners = {
            let mut inner = self.inner.borrow_mut();
            let previous_id = inner.current.as_ref().map(|snapshot| snapshot.id.clone());
            inner.current = next;
            let next_id = inner.current.as_ref().map(|snapshot| snapshot.id.clone());
            let mut listeners = Vec::new();
            let mut ids = Vec::new();
            for id in [previous_id, next_id].into_iter().flatten() {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            for id in ids {
                if let Some(row) = inner.listeners.get(&id) {
                    listeners.extend(row.iter().map(|(_, listener)| listener.clone()));
                }
            }
            listeners
        };
        for listener in listeners {
            listener();
        }
    }

    pub fn subscribe(&self, id: impl Into<String>, listener: CopyListener) -> CopySubscription {
        let id = id.into();
        let token = {
            let mut inner = self.inner.borrow_mut();
            let token = inner.next_listener;
            inner.next_listener += 1;
            inner
                .listeners
                .entry(id.clone())
                .or_default()
                .push((token, listener));
            token
        };
        CopySubscription {
            store: self.inner.clone(),
            id,
            token,
        }
    }
}

pub fn is_expandable_value(value: &Value) -> bool {
    matches!(value, Value::Object(_) | Value::Array(_))
}

/// Entries in JavaScript property order: array indices in ascending order and
/// object keys in the input order preserved by serde_json's `preserve_order` map.
pub fn entries_of(value: &Value) -> Vec<(String, Value)> {
    match value {
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item.clone()))
            .collect(),
        Value::Object(map) => map
            .iter()
            .map(|(key, item)| (key.clone(), item.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

pub fn bracket_of(value: &Value) -> (&'static str, &'static str) {
    if value.is_array() {
        ("[", "]")
    } else {
        ("{", "}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewKind {
    Property,
    String,
    Number,
    Keyword,
    Other,
    Punctuation,
    Ellipsis,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewSegment {
    pub text: String,
    pub kind: PreviewKind,
}

fn segment(text: impl Into<String>, kind: PreviewKind) -> PreviewSegment {
    PreviewSegment {
        text: text.into(),
        kind,
    }
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).expect("serializing a string cannot fail")
}

/// Primitive rendering inside object/array previews.
pub fn preview_primitive(value: &Value) -> Vec<PreviewSegment> {
    match value {
        Value::Null => vec![segment("null", PreviewKind::Keyword)],
        Value::String(value) => vec![segment(json_string(value), PreviewKind::String)],
        Value::Number(value) => vec![segment(value.to_string(), PreviewKind::Number)],
        Value::Bool(value) => vec![segment(value.to_string(), PreviewKind::Keyword)],
        Value::Array(_) | Value::Object(_) => Vec::new(),
    }
}

/// Compact recursive preview (`{a: 1, …}` / `[1, …]`) with the exact depth and
/// cardinality limits of the TypeScript component.
pub fn preview_value(value: &Value, depth: usize) -> Vec<PreviewSegment> {
    if !is_expandable_value(value) {
        return preview_primitive(value);
    }
    let array = value.is_array();
    let entries = entries_of(value);
    let limit = if array {
        ARRAY_PREVIEW_LIMIT
    } else {
        OBJECT_PREVIEW_LIMIT
    };
    let (open, close) = bracket_of(value);
    let mut out = vec![segment(open, PreviewKind::Punctuation)];
    if depth >= PREVIEW_DEPTH_LIMIT {
        out.push(segment("…", PreviewKind::Ellipsis));
    } else {
        for (index, (key, item)) in entries.iter().take(limit).enumerate() {
            if index > 0 {
                out.push(segment(", ", PreviewKind::Punctuation));
            }
            if !array {
                out.push(segment(key.clone(), PreviewKind::Property));
                out.push(segment(": ", PreviewKind::Punctuation));
            }
            out.extend(preview_value(item, depth + 1));
        }
        if entries.len() > limit {
            out.push(segment(", …", PreviewKind::Ellipsis));
        }
    }
    out.push(segment(close, PreviewKind::Punctuation));
    out
}

/// Primitive rendering for expanded leaf rows.
pub fn primitive_value(value: &Value) -> Vec<PreviewSegment> {
    match value {
        Value::Null => vec![segment("null", PreviewKind::Keyword)],
        Value::String(value) => vec![segment(json_string(value), PreviewKind::String)],
        Value::Bool(value) => vec![segment(value.to_string(), PreviewKind::Keyword)],
        Value::Number(value) => vec![segment(value.to_string(), PreviewKind::Number)],
        Value::Array(_) | Value::Object(_) => Vec::new(),
    }
}

pub fn field_text(field: &str) -> String {
    if field.is_empty() {
        "\"\"".into()
    } else {
        field.into()
    }
}

/// Collision-resistant path id (`n0` for numeric segments, `s<len>:<key>` for keys).
pub fn path_id(path: &[JsonPathSegment]) -> String {
    path.iter()
        .map(|part| match part {
            JsonPathSegment::Index(index) => format!("n{index}"),
            JsonPathSegment::Key(key) => format!("s{}:{key}", key.encode_utf16().count()),
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// `$` plus JavaScript property access notation.
pub fn formatted_path(path: &[JsonPathSegment]) -> String {
    let mut result = String::from("$");
    for part in path {
        match part {
            JsonPathSegment::Index(index) => result.push_str(&format!("[{index}]")),
            JsonPathSegment::Key(key) => {
                let simple = {
                    let mut chars = key.chars();
                    matches!(chars.next(), Some(c) if c == '_' || c == '$' || c.is_ascii_alphabetic())
                        && key
                            .chars()
                            .all(|c| c == '_' || c == '$' || c.is_ascii_alphanumeric())
                };
                if simple {
                    result.push('.');
                    result.push_str(key);
                } else {
                    result.push('[');
                    result.push_str(&json_string(key));
                    result.push(']');
                }
            }
        }
    }
    result
}

pub fn copy_text(target: &RowTarget, mode: CopyMode) -> String {
    match mode {
        CopyMode::Path => formatted_path(&target.path),
        CopyMode::PrettyJson => serde_json::to_string_pretty(&target.value).unwrap_or_default(),
        CopyMode::Json => serde_json::to_string(&target.value).unwrap_or_default(),
        CopyMode::Value => match &target.value {
            Value::String(value) => value.clone(),
            other => serde_json::to_string(other).unwrap_or_default(),
        },
    }
}

/// Optional shared string wrapping preference.
#[derive(Clone)]
pub struct StringWrapping {
    pub label: String,
    pub get_default: Arc<dyn Fn() -> bool + Send + Sync>,
    pub set_default: Arc<dyn Fn(bool) + Send + Sync>,
}

/// Props-like construction input for [`JsonTreeView`].
#[derive(Clone)]
pub struct JsonTreeOptions {
    pub data: Value,
    pub label: String,
    pub collapsed_string_lines: usize,
    pub string_wrapping: Option<StringWrapping>,
    pub copyable: bool,
    pub expand_top_level: bool,
    pub labels: JsonTreeLabels,
}

impl JsonTreeOptions {
    pub fn new(data: Value, label: impl Into<String>, labels: JsonTreeLabels) -> Self {
        Self {
            data,
            label: label.into(),
            collapsed_string_lines: 3,
            string_wrapping: None,
            copyable: true,
            expand_top_level: true,
            labels,
        }
    }
}

/// Compute the initial roving tab stop exactly as `JsonTree` does.
pub fn initial_tab_stop(data: &Value, expand_top_level: bool) -> Option<String> {
    let entries = entries_of(data);
    if expand_top_level {
        entries
            .iter()
            .enumerate()
            .find(|(_, (_, value))| is_expandable_value(value) && !entries_of(value).is_empty())
            .map(|(index, (key, _))| {
                path_id(&[if data.is_array() {
                    JsonPathSegment::Index(index)
                } else {
                    JsonPathSegment::Key(key.clone())
                }])
            })
    } else if is_expandable_value(data) && !entries.is_empty() {
        Some(path_id(&[]))
    } else {
        None
    }
}

/// A platform-neutral keyboard model for expander order. The GPUI adapter uses
/// the same order for ArrowUp/ArrowDown wrapping.
pub fn visible_expanders(
    data: &Value,
    expanded: &HashSet<String>,
    expand_top_level: bool,
) -> Vec<String> {
    fn visit(
        value: &Value,
        path: &mut Vec<JsonPathSegment>,
        expanded: &HashSet<String>,
        out: &mut Vec<String>,
    ) {
        let entries = entries_of(value);
        if entries.is_empty() {
            return;
        }
        let id = path_id(path);
        out.push(id.clone());
        if !expanded.contains(&id) {
            return;
        }
        let array = value.is_array();
        for (index, (key, item)) in entries.iter().enumerate() {
            path.push(if array {
                JsonPathSegment::Index(index)
            } else {
                JsonPathSegment::Key(key.clone())
            });
            visit(item, path, expanded, out);
            path.pop();
        }
    }
    let mut out = Vec::new();
    if expand_top_level {
        let entries = entries_of(data);
        for (index, (key, item)) in entries.iter().enumerate() {
            let mut path = vec![if data.is_array() {
                JsonPathSegment::Index(index)
            } else {
                JsonPathSegment::Key(key.clone())
            }];
            visit(item, &mut path, expanded, &mut out);
        }
    } else {
        visit(data, &mut Vec::new(), expanded, &mut out);
    }
    out
}

/// JSON tree view. Expansion state is row-local in React; here it is retained
/// centrally by stable path id so replacing the value can reset it deliberately.
pub struct JsonTreeView {
    options: JsonTreeOptions,
    expanded_nodes: HashSet<String>,
    expanded_strings: HashSet<String>,
    wrapped_strings: HashSet<String>,
    copy_snapshot: Option<CopySnapshot>,
    copy_epoch: u64,
    tab_stop_id: Option<String>,
    expander_focus: HashMap<String, FocusHandle>,
    scroll: ScrollHandle,
}

impl JsonTreeView {
    pub fn new(options: JsonTreeOptions, _cx: &mut Context<Self>) -> Self {
        let mut expanded_nodes = HashSet::new();
        if !options.expand_top_level && is_expandable_value(&options.data) {
            expanded_nodes.insert(path_id(&[]));
        }
        let tab_stop_id = initial_tab_stop(&options.data, options.expand_top_level);
        Self {
            options,
            expanded_nodes,
            expanded_strings: HashSet::new(),
            wrapped_strings: HashSet::new(),
            copy_snapshot: None,
            copy_epoch: 0,
            tab_stop_id,
            expander_focus: HashMap::new(),
            scroll: ScrollHandle::new(),
        }
    }

    pub fn set_data(&mut self, data: Value) {
        self.options.data = data;
        self.expanded_nodes.clear();
        if !self.options.expand_top_level && is_expandable_value(&self.options.data) {
            self.expanded_nodes.insert(path_id(&[]));
        }
        self.expanded_strings.clear();
        self.copy_snapshot = None;
        self.copy_epoch += 1;
        self.tab_stop_id = initial_tab_stop(&self.options.data, self.options.expand_top_level);
    }

    fn focus_for(&mut self, id: &str, cx: &mut Context<Self>) -> FocusHandle {
        self.expander_focus
            .entry(id.into())
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    fn focus_expander(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_stop_id = Some(id.into());
        self.focus_for(id, cx).focus(window);
    }

    fn move_expander_focus(
        &mut self,
        current_id: &str,
        direction: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let expanders = visible_expanders(
            &self.options.data,
            &self.expanded_nodes,
            self.options.expand_top_level,
        );
        if expanders.is_empty() {
            return;
        }
        let current = expanders.iter().position(|id| id == current_id);
        let Some(current) = current else {
            return;
        };
        let next = if direction < 0 {
            (current + expanders.len() - 1) % expanders.len()
        } else {
            (current + 1) % expanders.len()
        };
        let target = expanders[next].clone();
        self.focus_expander(&target, window, cx);
    }

    fn collapse_node_and_descendants(&mut self, id: &str) {
        self.expanded_nodes.remove(id);
        if id.is_empty() {
            self.expanded_nodes.clear();
            self.expanded_strings.clear();
            self.wrapped_strings.clear();
            return;
        }
        let prefix = format!("{id}/");
        self.expanded_nodes
            .retain(|node| !node.starts_with(&prefix));
        self.expanded_strings
            .retain(|node| !node.starts_with(&prefix));
        self.wrapped_strings
            .retain(|node| !node.starts_with(&prefix));
    }

    fn toggle_node(&mut self, id: &str) {
        if self.expanded_nodes.contains(id) {
            self.collapse_node_and_descendants(id);
        } else {
            self.expanded_nodes.insert(id.into());
        }
    }

    fn copy_target(&mut self, target: RowTarget, mode: CopyMode, cx: &mut Context<Self>) {
        self.copy_epoch += 1;
        let epoch = self.copy_epoch;
        let id = path_id(&target.path);
        cx.write_to_clipboard(ClipboardItem::new_string(copy_text(&target, mode)));
        self.copy_snapshot = Some(CopySnapshot {
            id,
            target,
            state: CopyState::Copied,
            menu_open: false,
        });
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(COPY_FEEDBACK_MS)).await;
            let _ = view.update(cx, |this, cx| {
                if this.copy_epoch == epoch {
                    if let Some(snapshot) = &mut this.copy_snapshot {
                        snapshot.state = CopyState::Idle;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn open_copy_menu(&mut self, target: RowTarget) {
        let id = path_id(&target.path);
        let state = self
            .copy_snapshot
            .as_ref()
            .filter(|snapshot| snapshot.id == id)
            .map_or(CopyState::Idle, |snapshot| snapshot.state);
        self.copy_snapshot = Some(CopySnapshot {
            id,
            target,
            state,
            menu_open: true,
        });
    }

    fn clear_copy_target(&mut self) {
        self.copy_epoch += 1;
        self.copy_snapshot = None;
    }

    fn preview_element(segments: &[PreviewSegment], colors: JsonTreeColors) -> AnyElement {
        let mut row = div().flex().flex_wrap().items_baseline().min_w_0();
        for segment in segments {
            let color = match segment.kind {
                PreviewKind::Property => colors.property,
                PreviewKind::String => colors.string,
                PreviewKind::Number => colors.number,
                PreviewKind::Keyword => colors.keyword,
                PreviewKind::Other => colors.label_secondary,
                PreviewKind::Punctuation => colors.punctuation,
                PreviewKind::Ellipsis => colors.label_tertiary,
            };
            row = row.child(
                div()
                    .flex_none()
                    .text_color(color)
                    .child(segment.text.clone()),
            );
        }
        row.into_any_element()
    }

    fn field_element(
        &self,
        field: Option<&str>,
        expandable: bool,
        node_id: String,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let field = field?;
        let p = cx.theme().palette;
        let colors = JsonTreeColors::from_palette(&p);
        let label = format!("{}:", field_text(field));
        let mut element = div()
            .id(ElementId::Name(
                format!("json-field-{node_id}-{field}").into(),
            ))
            .flex_none()
            .mr(px(geometry::LABEL_GAP))
            .text_color(colors.property)
            .child(label);
        if expandable {
            element = element
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_node(&node_id);
                    cx.notify();
                }));
        }
        Some(element.into_any_element())
    }

    fn copy_action(
        &self,
        target: RowTarget,
        persistent: bool,
        group: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let object = is_expandable_value(&target.value);
        let id = path_id(&target.path);
        let snapshot = self
            .copy_snapshot
            .as_ref()
            .filter(|snapshot| snapshot.id == id);
        let state = snapshot.map_or(CopyState::Idle, |snapshot| snapshot.state);
        let menu_open = snapshot.is_some_and(|snapshot| snapshot.menu_open);
        let visible = persistent || snapshot.is_some();
        let _action_label = match state {
            CopyState::Copied => self.options.labels.copied.clone(),
            CopyState::Failed => self.options.labels.copy_failed.clone(),
            CopyState::Idle if object => self.options.labels.copy_pretty_json.clone(),
            CopyState::Idle => self.options.labels.copy_value.clone(),
        };
        let target_copy = target.clone();
        let mode = if object {
            CopyMode::PrettyJson
        } else {
            CopyMode::Value
        };
        let mut button = div()
            .id(ElementId::Name(format!("json-copy-{id}").into()))
            .flex()
            .items_center()
            .justify_center()
            .w(px(geometry::ACTION_SIZE_WIDTH))
            .h(px(geometry::ACTION_SIZE_HEIGHT))
            .rounded(px(2.))
            .cursor_pointer()
            .text_color(match state {
                CopyState::Failed => p.alias_state_error_primary,
                CopyState::Copied => p.alias_state_business_primary,
                CopyState::Idle => p.alias_label_secondary,
            })
            .hover(move |style| style.text_color(p.alias_label_primary))
            .focus_ring(cx)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                let _ = window;
                this.copy_target(target_copy.clone(), mode, cx);
                cx.notify();
            }))
            .child(if state == CopyState::Copied {
                IconCheckOutlineRegular(12.0).into_any_element()
            } else {
                IconCopyOutlineRegular(12.0).into_any_element()
            });
        let target_menu = target.clone();
        button = button.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.open_copy_menu(target_menu.clone());
                cx.notify();
            }),
        );
        let mut slot = div()
            .flex()
            .items_center()
            .justify_center()
            .w(px(geometry::COPY_SLOT_WIDTH))
            .h(px(geometry::COPY_SLOT_HEIGHT))
            .opacity(if visible || menu_open { 1.0 } else { 0.0 })
            .group_hover(group, |slot| slot.opacity(1.0))
            .child(button);
        if menu_open {
            let entries = if object {
                object_copy_menu_items(&self.options.labels)
            } else {
                value_copy_menu_items(&self.options.labels)
            };
            let mut menu = div()
                .absolute()
                .top(px(geometry::COPY_SLOT_HEIGHT + 2.0))
                .right_0()
                .flex()
                .flex_col()
                .p(px(4.))
                .rounded(px(6.))
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_layer_1)
                .shadow(crate::units::u129a::styles::shadow_lv3());
            for entry in entries {
                if let MenuEntry::Item(item) = entry {
                    let target_select = target.clone();
                    let item_id = item.id.clone();
                    menu = menu.child(
                        div()
                            .id(ElementId::Name(
                                format!("json-copy-menu-{id}-{}", item.id).into(),
                            ))
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(4.))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                            .child(item.label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(mode) = CopyMode::parse(&item_id) {
                                    this.copy_target(target_select.clone(), mode, cx);
                                }
                                cx.notify();
                            })),
                    );
                }
            }
            slot = slot.child(menu);
        }
        slot.into_any_element()
    }

    fn string_truncated(value: &str, collapsed_lines: usize) -> bool {
        // Native text measurement belongs to the render host. This deterministic
        // approximation preserves the newline cases exactly and uses the sheet's
        // 12px code font to estimate wrapped columns for very long single lines.
        let explicit = value.split('\n').count();
        explicit > collapsed_lines || (explicit == 1 && value.len() > collapsed_lines * 72)
    }

    fn render_string(
        &self,
        value: &str,
        field: Option<&str>,
        path: JsonPath,
        last_element: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let colors = JsonTreeColors::from_palette(&p);
        let node_id = path_id(&path);
        let expanded = self.expanded_strings.contains(&node_id);
        let comma = (!last_element).then(|| {
            div()
                .flex_none()
                .text_color(colors.punctuation)
                .child(",")
                .into_any_element()
        });
        if expanded {
            let wrapped = self.wrapped_strings.contains(&node_id);
            let mut actions = div()
                .absolute()
                .top(px(1.))
                .right(px(4.))
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(16.));
            if let Some(wrapping) = &self.options.string_wrapping {
                let wrapping = wrapping.clone();
                let wrap_id = node_id.clone();
                actions = actions.child(
                    div()
                        .id(ElementId::Name(format!("json-wrap-{node_id}").into()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(geometry::ACTION_SIZE_WIDTH))
                        .h(px(geometry::ACTION_SIZE_HEIGHT))
                        .rounded(px(2.))
                        .cursor_pointer()
                        .text_color(if wrapped {
                            p.alias_state_business_primary
                        } else {
                            p.alias_label_secondary
                        })
                        .child(IconWrapLinesOutlineRegular(12.0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let id = wrap_id.clone();
                            let next = !this.wrapped_strings.contains(&id);
                            if next {
                                this.wrapped_strings.insert(id);
                            } else {
                                this.wrapped_strings.remove(&id);
                            }
                            (wrapping.set_default)(next);
                            cx.notify();
                        })),
                );
            }
            let collapse_id = node_id.clone();
            actions = actions.child(
                div()
                    .id(ElementId::Name(
                        format!("json-collapse-string-{collapse_id}").into(),
                    ))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(geometry::ACTION_SIZE_WIDTH))
                    .h(px(geometry::ACTION_SIZE_HEIGHT))
                    .cursor_pointer()
                    .text_color(p.alias_label_secondary)
                    .child("↙")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.expanded_strings.remove(&collapse_id);
                        cx.notify();
                    })),
            );
            actions = actions.child(self.copy_action(
                RowTarget {
                    path: path.clone(),
                    value: Value::String(value.into()),
                },
                true,
                "json-string-expanded",
                cx,
            ));
            let mut raw = div()
                .mt(px(4.))
                .ml(px(12.))
                .max_w_full()
                .overflow_hidden()
                .text_color(colors.label_primary)
                .child(value.to_owned());
            if wrapped {
                raw = raw.whitespace_normal();
            } else {
                raw = raw.whitespace_nowrap();
            }
            return div()
                .relative()
                .flex()
                .flex_col()
                .children(self.field_element(field, false, String::new(), cx))
                .child(raw)
                .children(comma)
                .child(actions)
                .into_any_element();
        }

        let truncated = Self::string_truncated(value, self.options.collapsed_string_lines);
        let expand_id = node_id.clone();
        let wrapping_default = self
            .options
            .string_wrapping
            .as_ref()
            .map(|wrapping| (wrapping.get_default)())
            .unwrap_or(false);
        let copy = self.options.copyable.then(|| {
            self.copy_action(
                RowTarget {
                    path: path.clone(),
                    value: Value::String(value.into()),
                },
                false,
                "json-string-collapsed",
                cx,
            )
        });
        let mut text = div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .max_h(px(geometry::collapsed_string_height(
                self.options.collapsed_string_lines,
            )))
            .overflow_hidden()
            .pl(px(geometry::string_text_hanging_indent()))
            .children(self.field_element(field, false, String::new(), cx))
            .child(
                div()
                    .flex_none()
                    .text_color(colors.string)
                    .child(json_string(value)),
            )
            .children(comma);
        if truncated {
            text = text.child(
                div()
                    .id(ElementId::Name(
                        format!("json-expand-string-{expand_id}").into(),
                    ))
                    .flex_none()
                    .cursor_pointer()
                    .text_color(colors.label_secondary)
                    .hover(move |style| style.text_color(colors.label_primary))
                    .child(format!("…{}", self.options.labels.expand_node))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if wrapping_default {
                            this.wrapped_strings.insert(expand_id.clone());
                        }
                        this.expanded_strings.insert(expand_id.clone());
                        cx.notify();
                    })),
            );
        }
        if let Some(copy) = copy {
            div()
                .flex()
                .items_start()
                .min_w_0()
                .child(copy)
                .child(text)
                .into_any_element()
        } else {
            text.into_any_element()
        }
    }

    fn render_node(
        &mut self,
        value: Value,
        field: Option<String>,
        path: JsonPath,
        last_element: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let colors = JsonTreeColors::from_palette(&p);
        let node_id = path_id(&path);
        let group: &'static str = "json-tree-row";
        let target = RowTarget {
            path: path.clone(),
            value: value.clone(),
        };
        let mut header = div()
            .flex()
            .items_start()
            .min_h(px(geometry::LINE_HEIGHT))
            .flex_wrap();
        if self.options.copyable && !value.is_string() {
            // The slot is positioned by the row wrapper below.
        }
        let mut children = Vec::new();
        if let Value::String(text) = &value {
            header = header.child(self.render_string(
                text,
                field.as_deref(),
                path.clone(),
                last_element,
                cx,
            ));
        } else if !is_expandable_value(&value) {
            if let Some(field) = self.field_element(field.as_deref(), false, node_id.clone(), cx) {
                header = header.child(field);
            }
            for segment in primitive_value(&value) {
                let color = match segment.kind {
                    PreviewKind::String => colors.string,
                    PreviewKind::Number => colors.number,
                    PreviewKind::Keyword => colors.keyword,
                    _ => colors.label_secondary,
                };
                header = header.child(div().flex_none().text_color(color).child(segment.text));
            }
            if !last_element {
                header = header.child(div().flex_none().text_color(colors.punctuation).child(","));
            }
        } else {
            let entries = entries_of(&value);
            let expandable = !entries.is_empty();
            let (open, close) = bracket_of(&value);
            if !expandable {
                if let Some(field) =
                    self.field_element(field.as_deref(), false, node_id.clone(), cx)
                {
                    header = header.child(field);
                }
                header = header
                    .child(div().flex_none().text_color(colors.punctuation).child(open))
                    .child(
                        div()
                            .flex_none()
                            .text_color(colors.punctuation)
                            .child(close),
                    );
                if !last_element {
                    header =
                        header.child(div().flex_none().text_color(colors.punctuation).child(","));
                }
            } else {
                let expanded = self.expanded_nodes.contains(&node_id);
                let focus = self
                    .focus_for(&node_id, cx)
                    .tab_stop(self.tab_stop_id.as_deref() == Some(&node_id));
                let toggle_id = node_id.clone();
                let key_id = toggle_id.clone();
                let arrow = if expanded { "▾" } else { "▸" };
                header = header.child(
                    div()
                        .id(ElementId::Name(format!("json-expander-{node_id}").into()))
                        .flex_none()
                        .w(px(geometry::EXPANDER_WIDTH))
                        .h(px(geometry::EXPANDER_HEIGHT))
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_size(px(9.))
                        .text_color(colors.icon)
                        .tab_index(0)
                        .tab_stop(self.tab_stop_id.as_deref() == Some(&node_id))
                        .track_focus(&focus)
                        .focus_ring(cx)
                        .child(arrow)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus_expander(&toggle_id, window, cx);
                            this.toggle_node(&toggle_id);
                            cx.notify();
                        }))
                        .on_key_down(cx.listener(move |this, key: &KeyDownEvent, window, cx| {
                            match key.keystroke.key.as_str() {
                                "arrowright" => {
                                    window.prevent_default();
                                    this.expanded_nodes.insert(key_id.clone());
                                    cx.notify();
                                }
                                "arrowleft" => {
                                    window.prevent_default();
                                    this.collapse_node_and_descendants(&key_id);
                                    cx.notify();
                                }
                                "arrowdown" => {
                                    window.prevent_default();
                                    this.move_expander_focus(&key_id, 1, window, cx);
                                    cx.notify();
                                }
                                "arrowup" => {
                                    window.prevent_default();
                                    this.move_expander_focus(&key_id, -1, window, cx);
                                    cx.notify();
                                }
                                _ => {}
                            }
                        })),
                );
                if let Some(field) = self.field_element(field.as_deref(), true, node_id.clone(), cx)
                {
                    header = header.child(field);
                }
                header = header.child(Self::preview_element(&preview_value(&value, 0), colors));
                if !last_element {
                    header =
                        header.child(div().flex_none().text_color(colors.punctuation).child(","));
                }
                if expanded {
                    let array = value.is_array();
                    let count = entries.len();
                    for (index, (key, item)) in entries.into_iter().enumerate() {
                        let mut child_path = path.clone();
                        child_path.push(if array {
                            JsonPathSegment::Index(index)
                        } else {
                            JsonPathSegment::Key(key.clone())
                        });
                        children.push(self.render_node(
                            item,
                            Some(key),
                            child_path,
                            index + 1 == count,
                            cx,
                        ));
                    }
                }
            }
        }
        let mut row = div()
            .relative()
            .flex()
            .flex_col()
            .min_h(px(geometry::LINE_HEIGHT))
            .pl(px(geometry::ROW_INDENT))
            .group(group)
            .hover(move |style| style.bg(colors.hover))
            .child(header)
            .children(children);
        if self.options.copyable && !value.is_string() {
            let persistent = false;
            row = row.child(
                div()
                    .absolute()
                    .right_0()
                    .top_0()
                    .child(self.copy_action(target, persistent, group, cx)),
            );
        }
        row.into_any_element()
    }
}

impl Render for JsonTreeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let colors = JsonTreeColors::from_palette(&p);
        let typography = cx.theme().typography.clone();
        let data = self.options.data.clone();
        let entries = entries_of(&data);
        let scroll = self.scroll.clone();
        let root = div()
            .id("json-tree")
            .relative()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .bg(colors.background)
            .text_color(colors.label_primary)
            .font_family(typography.code_family)
            .text_size(px(geometry::FONT_SIZE))
            .line_height(px(geometry::LINE_HEIGHT))
            .on_click(cx.listener(|this, _, _, cx| {
                if this
                    .copy_snapshot
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.menu_open)
                {
                    this.clear_copy_target();
                    cx.notify();
                }
            }));
        let content = if self.options.expand_top_level {
            let (open, close) = bracket_of(&data);
            let mut rows = Vec::new();
            let count = entries.len();
            for (index, (key, value)) in entries.into_iter().enumerate() {
                let path = vec![if data.is_array() {
                    JsonPathSegment::Index(index)
                } else {
                    JsonPathSegment::Key(key.clone())
                }];
                rows.push(self.render_node(value, Some(key), path, index + 1 == count, cx));
            }
            div()
                .flex()
                .flex_col()
                .pt(px(geometry::CONTAINER_PADDING_TOP))
                .pb(px(geometry::CONTAINER_PADDING_BOTTOM))
                .pl(px(geometry::EXPANDED_TOP_LEVEL_PADDING_LEFT))
                .pr(px(geometry::CONTAINER_PADDING_X))
                .child(
                    div()
                        .min_h(px(geometry::LINE_HEIGHT))
                        .text_color(colors.punctuation)
                        .child(open),
                )
                .children(rows)
                .child(
                    div()
                        .min_h(px(geometry::LINE_HEIGHT))
                        .text_color(colors.punctuation)
                        .child(close),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .pt(px(geometry::CONTAINER_PADDING_TOP))
                .pb(px(geometry::CONTAINER_PADDING_BOTTOM))
                .px(px(geometry::CONTAINER_PADDING_X))
                .child(self.render_node(data, None, Vec::new(), true, cx))
                .into_any_element()
        };
        root.child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn path(parts: &[JsonPathSegment]) -> JsonPath {
        parts.to_vec()
    }

    #[test]
    fn entries_brackets_and_preview_match_typescript_limits() {
        let object = json!({"a":1,"b":2,"c":3,"d":4,"e":5});
        assert_eq!(bracket_of(&object), ("{", "}"));
        let text = preview_value(&object, 0)
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<String>();
        assert_eq!(text, "{a: 1, b: 2, c: 3, d: 4, …}");
        let array = json!([1, 2, 3, 4, 5, 6]);
        let text = preview_value(&array, 0)
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<String>();
        assert_eq!(text, "[1, 2, 3, 4, 5, …]");
        let nested = json!({"x":{"y":{"z":1}}});
        let text = preview_value(&nested, 0)
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<String>();
        assert_eq!(text, "{x: {y: {…}}}");
    }

    #[test]
    fn path_ids_and_formatted_paths_are_collision_resistant() {
        let path = path(&[
            JsonPathSegment::Key("a b".into()),
            JsonPathSegment::Index(12),
            JsonPathSegment::Key("$ok".into()),
            JsonPathSegment::Key("".into()),
        ]);
        assert_eq!(path_id(&path), "s3:a b/n12/s3:$ok/s0:");
        assert_eq!(formatted_path(&path), "$[\"a b\"][12].$ok[\"\"]");
    }

    #[test]
    fn copy_text_matches_modes() {
        let target = RowTarget {
            path: vec![JsonPathSegment::Key("a".into()), JsonPathSegment::Index(0)],
            value: json!({"x":"y"}),
        };
        assert_eq!(copy_text(&target, CopyMode::Path), "$.a[0]");
        assert_eq!(copy_text(&target, CopyMode::Json), "{\"x\":\"y\"}");
        assert_eq!(
            copy_text(&target, CopyMode::PrettyJson),
            "{\n  \"x\": \"y\"\n}"
        );
        let primitive = RowTarget {
            path: vec![],
            value: json!("raw"),
        };
        assert_eq!(copy_text(&primitive, CopyMode::Value), "raw");
    }

    #[test]
    fn copy_store_notifies_only_old_and_new_row_ids() {
        let store = CopyStore::new();
        let calls = Rc::new(RefCell::new(Vec::new()));
        let a_calls = calls.clone();
        let b_calls = calls.clone();
        let _a = store.subscribe("a", Rc::new(move || a_calls.borrow_mut().push('a')));
        let _b = store.subscribe("b", Rc::new(move || b_calls.borrow_mut().push('b')));
        let target = |id: &str| RowTarget {
            path: vec![JsonPathSegment::Key(id.into())],
            value: json!(1),
        };
        store.set(Some(CopySnapshot {
            id: "a".into(),
            target: target("a"),
            state: CopyState::Idle,
            menu_open: false,
        }));
        assert_eq!(calls.borrow().as_slice(), &['a']);
        store.set(Some(CopySnapshot {
            id: "b".into(),
            target: target("b"),
            state: CopyState::Idle,
            menu_open: false,
        }));
        assert_eq!(calls.borrow().as_slice(), &['a', 'a', 'b']);
        store.set(None);
        assert_eq!(calls.borrow().as_slice(), &['a', 'a', 'b', 'b']);
    }

    #[test]
    fn initial_tab_stop_matches_top_level_modes() {
        let data = json!({"plain":1,"nested":{"x":2}});
        assert_eq!(initial_tab_stop(&data, true), Some("s6:nested".into()));
        assert_eq!(initial_tab_stop(&data, false), Some(String::new()));
        assert_eq!(initial_tab_stop(&json!({"plain":1}), true), None);
    }
}
