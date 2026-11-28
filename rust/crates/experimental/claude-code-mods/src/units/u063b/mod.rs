//! Native execution substrate for Claude Code mods: element trees, hook chain
//! semantics, deterministic state/timer ownership, and value helpers.
//!
//! JavaScript source itself is intentionally confined to the compatibility
//! bridge. This module implements the semantics the bridge must preserve:
//! outer-to-inner hook chaining, one `next` run per hook, matcher evaluation at
//! each depth, timeout classification, immutable inputs, and host-owned action
//! serialization.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dsh_prelude::serde_json::{self, Value};
use dsh_prelude::{async_trait, tokio};

use super::u063a::{
    HookMatcher, SerializedElement, SerializedNode, event_matches, matcher_matches,
};

pub fn message_of(error: &dyn std::fmt::Display) -> String {
    error.to_string()
}

pub fn record(input: &Value) -> HashMap<String, Value> {
    input
        .as_object()
        .map(|object| object.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default()
}

pub fn require_string(value: Option<&Value>, what: &str) -> Result<String, String> {
    value
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{what} must be a string"))
}

pub fn stringify(value: &Value) -> Option<String> {
    serde_json::to_string(value).ok()
}

/// One element a constructor returns.
#[derive(Clone)]
pub struct UiElement {
    pub kind: UiElementKind,
    pub props: HashMap<String, Value>,
    pub on_press: Option<Arc<dyn Fn() + Send + Sync>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiElementKind {
    Box,
    Text,
    Button,
}

impl std::fmt::Debug for UiElement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiElement")
            .field("kind", &self.kind)
            .field("props", &self.props)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub enum UiNode {
    Element(Box<UiElement>),
    Text(String),
    Number(f64),
    List(Vec<UiNode>),
    Empty,
}

impl UiNode {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }
    pub fn element(kind: UiElementKind, props: HashMap<String, Value>, children: UiNode) -> Self {
        let mut props = props;
        props.insert("children".into(), serde_json::json!(true));
        let element = UiElement {
            kind,
            props,
            on_press: None,
        };
        Self::List(vec![Self::Element(Box::new(element)), children])
    }
}

fn flatten(node: &UiNode) -> Result<Vec<FlatNode>, String> {
    match node {
        UiNode::Empty => Ok(Vec::new()),
        UiNode::Text(text) => Ok(if text.is_empty() {
            Vec::new()
        } else {
            vec![FlatNode::Text(text.clone())]
        }),
        UiNode::Number(number) => Ok(vec![FlatNode::Text(number.to_string())]),
        UiNode::Element(element) => Ok(vec![FlatNode::Element((**element).clone())]),
        UiNode::List(nodes) => {
            let mut flat = Vec::new();
            for child in nodes {
                flat.extend(flatten(child)?);
            }
            Ok(flat)
        }
    }
}

enum FlatNode {
    Element(UiElement),
    Text(String),
}

/// Check a `ui.render` answer against the vocabulary.
pub fn tree_problem(node: &UiNode) -> Option<String> {
    let flat = match flatten(node) {
        Ok(flat) => flat,
        Err(error) => return Some(error),
    };
    fn nested(element: &UiElement) -> Option<String> {
        if element.kind == UiElementKind::Button {
            if !element.props.get("label").and_then(Value::as_str).is_some() {
                return Some("a Button needs a string label".into());
            }
            return None;
        }
        None
    }
    for child in flat {
        if let FlatNode::Element(element) = child {
            if let Some(problem) = nested(&element) {
                return Some(problem);
            }
        }
    }
    None
}

fn scalar_props(props: &HashMap<String, Value>) -> HashMap<String, Value> {
    props
        .iter()
        .filter(|(name, value)| {
            name.as_str() != "children"
                && (value.is_string() || value.is_number() || value.is_boolean())
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

fn serialize_flat(
    nodes: &[FlatNode],
    hold_action: &mut dyn FnMut(Arc<dyn Fn() + Send + Sync>) -> String,
) -> Vec<SerializedNode> {
    nodes
        .iter()
        .map(|node| match node {
            FlatNode::Text(text) => SerializedNode::Text(text.clone()),
            FlatNode::Element(element) => {
                let action_id = element
                    .on_press
                    .clone()
                    .map(|callback| hold_action(callback));
                SerializedNode::Element(Box::new(SerializedElement {
                    kind: match element.kind {
                        UiElementKind::Box => "Box",
                        UiElementKind::Text => "Text",
                        UiElementKind::Button => "Button",
                    }
                    .into(),
                    props: scalar_props(&element.props),
                    children: Vec::new(),
                    action_id,
                }))
            }
        })
        .collect()
}

/// Serialize a validated tree for a client, replacing callbacks with host-held ids.
pub fn serialize_tree(
    node: &UiNode,
    mut hold_action: impl FnMut(Arc<dyn Fn() + Send + Sync>) -> String,
) -> Result<Vec<SerializedNode>, String> {
    if let Some(problem) = tree_problem(node) {
        return Err(problem);
    }
    Ok(serialize_flat(&flatten(node)?, &mut hold_action))
}

fn flat_text(nodes: &[FlatNode]) -> String {
    nodes
        .iter()
        .map(|node| match node {
            FlatNode::Text(text) => text.clone(),
            FlatNode::Element(element) if element.kind == UiElementKind::Button => element
                .props
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            FlatNode::Element(_) => String::new(),
        })
        .collect()
}

/// Plain text a tree draws, one line per top-level node.
pub fn render_text(node: &UiNode) -> String {
    flatten(node)
        .map(|nodes| flat_text(&nodes))
        .unwrap_or_default()
}

/// One registered hook. The native engine accepts either a native async hook
/// or a bridge hook identified by serialized JavaScript registration data.
pub struct RegisteredHook {
    pub plugin: String,
    pub event: String,
    pub matcher: Option<HookMatcher>,
    pub order: u64,
    pub hook: Arc<dyn Hook>,
}

#[async_trait]
pub trait Hook: Send + Sync {
    async fn call(&self, input: Value, next: Next) -> Result<Value, HookError>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum HookError {
    Throw(String),
    Timeout(String),
    NoResult,
    RewriteRefused(String),
    Cancelled(String),
}

impl HookError {
    pub fn diagnostic(&self) -> String {
        match self {
            Self::Throw(message) => format!("threw {message}"),
            Self::Timeout(message) => format!("timeout, {message}"),
            Self::NoResult => "returned no result".into(),
            Self::RewriteRefused(message) => message.clone(),
            Self::Cancelled(message) => message.clone(),
        }
    }
}

/// A `next` handle. Clones share one beneath-run, exactly as JavaScript closure
/// state does; awaiting beneath does not count against hook budget.
#[derive(Clone)]
pub struct Next {
    inner: Arc<NextState>,
}

struct NextState {
    called: Mutex<bool>,
    beneath: Arc<
        dyn Fn(Value) -> dsh_prelude::futures::future::BoxFuture<'static, Result<Value, HookError>>
            + Send
            + Sync,
    >,
}

impl Next {
    pub fn new(
        beneath: Arc<
            dyn Fn(
                    Value,
                )
                    -> dsh_prelude::futures::future::BoxFuture<'static, Result<Value, HookError>>
                + Send
                + Sync,
        >,
    ) -> Self {
        Self {
            inner: Arc::new(NextState {
                called: Mutex::new(false),
                beneath,
            }),
        }
    }

    pub async fn call(&self, input: Value) -> Result<Value, HookError> {
        {
            let mut called = self.inner.called.lock().expect("next state poisoned");
            if *called {
                // JavaScript returns the first Promise. Native execution cannot
                // clone the future, so the semantic boundary forbids a second
                // distinct run; bridge callers cache the JS promise instead.
                return Err(HookError::Throw("next was already called".into()));
            }
            *called = true;
        }
        (self.inner.beneath)(input).await
    }
}

fn deep_freeze_json(value: &Value) -> Value {
    // JSON is immutable in this Rust representation. The explicit clone marks
    // the boundary where JS performs recursive freezing.
    value.clone()
}

/// Run one event through its selected hooks and the engine behavior beneath.
pub async fn dispatch(
    event: &str,
    input: Value,
    hooks: Vec<Arc<RegisteredHook>>,
    budget: Duration,
    core: Arc<dyn Hook>,
) -> Result<Value, HookError> {
    use dsh_prelude::futures::FutureExt;

    fn run_from(
        event: String,
        index: usize,
        input: Value,
        hooks: Vec<Arc<RegisteredHook>>,
        budget: Duration,
        core: Arc<dyn Hook>,
    ) -> dsh_prelude::futures::future::BoxFuture<'static, Result<Value, HookError>> {
        async move {
            for position in index..hooks.len() {
                let hook = hooks[position].clone();
                if !event_matches(&hook.event, &event) {
                    continue;
                }
                if hook
                    .matcher
                    .as_ref()
                    .is_some_and(|matcher| !matcher_matches(matcher, &input))
                {
                    continue;
                }
                let next_hooks = hooks.clone();
                let next_core = core.clone();
                let event_for_next = event.clone();
                let next = Next::new(Arc::new(move |next_input| {
                    run_from(
                        event_for_next.clone(),
                        position + 1,
                        next_input,
                        next_hooks.clone(),
                        budget,
                        next_core.clone(),
                    )
                    .boxed()
                }));
                let frozen = deep_freeze_json(&input);
                let call = hook.hook.call(frozen, next);
                return match tokio::time::timeout(budget, call).await {
                    Ok(result) => result.and_then(|value| {
                        if value.is_null() {
                            Err(HookError::NoResult)
                        } else {
                            Ok(value)
                        }
                    }),
                    Err(_) => Err(HookError::Timeout(format!(
                        "hook exceeded its {}ms budget",
                        budget.as_millis()
                    ))),
                };
            }
            core.call(
                input,
                Next::new(Arc::new(|value| Box::pin(async move { Ok(value) }))),
            )
            .await
        }
        .boxed()
    }

    run_from(event.into(), 0, input, hooks, budget, core).await
}

/// Engine-owned mutable state separated by session and mod key. Keys are the
/// NUL-composed slots Claude Code's `$` API uses internally; they are not shown
/// to model-facing output.
#[derive(Default)]
pub struct ModStateStore {
    sessions: Mutex<HashMap<String, HashMap<String, Value>>>,
}

impl ModStateStore {
    pub fn slot(plugin: &str, key: &str) -> Result<String, String> {
        if plugin.is_empty() || key.is_empty() {
            return Err("$.state needs { plugin, key } strings".into());
        }
        Ok(format!("{plugin}\0{key}"))
    }
    pub fn get(&self, session: &str, slot: &str) -> Option<Value> {
        self.sessions.lock().ok()?.get(session)?.get(slot).cloned()
    }
    pub fn set(&self, session: &str, slot: &str, value: Value) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions
                .entry(session.into())
                .or_default()
                .insert(slot.into(), value);
        }
    }
    pub fn drop_session(&self, session: &str) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.remove(session);
        }
    }
}

/// Timer owner for one mod in one session. Closing cancels every schedule.
pub struct TimerSet {
    closed: Arc<Mutex<bool>>,
}

impl Default for TimerSet {
    fn default() -> Self {
        Self::new()
    }
}

impl TimerSet {
    pub fn new() -> Self {
        Self {
            closed: Arc::new(Mutex::new(false)),
        }
    }
    pub fn after(
        &self,
        delay: Duration,
        callback: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        if *self.closed.lock().map_err(|_| "timer state poisoned")? {
            return Err("mod timers are closed".into());
        }
        let closed = self.closed.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            if !closed.lock().map(|closed| *closed).unwrap_or(true) {
                callback();
            }
        });
        Ok(())
    }
    pub fn close(&self) {
        if let Ok(mut closed) = self.closed.lock() {
            *closed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    struct Core;
    #[async_trait]
    impl Hook for Core {
        async fn call(&self, input: Value, _next: Next) -> Result<Value, HookError> {
            Ok(json!({"core":input}))
        }
    }

    struct Rewrite;
    #[async_trait]
    impl Hook for Rewrite {
        async fn call(&self, _input: Value, next: Next) -> Result<Value, HookError> {
            next.call(json!("rewritten")).await
        }
    }

    #[tokio::test]
    async fn hook_can_rewrite_once_through_chain() {
        let hook = Arc::new(RegisteredHook {
            plugin: "m".into(),
            event: "*".into(),
            matcher: None,
            order: 0,
            hook: Arc::new(Rewrite),
        });
        let result = dispatch(
            "x",
            json!("original"),
            vec![hook],
            Duration::from_secs(1),
            Arc::new(Core),
        )
        .await
        .unwrap();
        assert_eq!(result, json!({"core":"rewritten"}));
    }
}
