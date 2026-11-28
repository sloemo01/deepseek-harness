//! Low-level utility semantics ported from `vendor/cordis/src/utils.ts`.
//!
//! JavaScript proxies, prototypes, symbols and generator objects do not exist in
//! Rust. This module keeps the observable parts explicit: stable symbol keys are
//! interned strings, disposal order is exact, prototype operations operate on an
//! explicit descriptor chain, and stack composition is string-for-string the
//! upstream algorithm. Call-site tracing is represented by `Traceable` values
//! instead of invisible proxies.

use dsh_prelude::serde_json::{Map, Value, json};
use std::{
    any::Any,
    collections::BTreeMap,
    fmt,
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

/// Type-erased object/service value used at Cordis composition boundaries.
pub type SharedAny = Arc<dyn Any + Send + Sync>;

/// Clone a type-erased value as `T` when the runtime type matches.
pub fn downcast_shared<T: Any + Send + Sync>(value: &SharedAny) -> Option<Arc<T>> {
    value.clone().downcast::<T>().ok()
}

/// Ordered collection of disposable values with deletion by value.
///
/// Upstream uses `WeakMap` purely as an object-identity index. Rust values are
/// reference counted rather than weak-key-collectable, so this port stores the
/// values inside the collection itself; callers that need weak lifetime keep a
/// weak reference in the stored value. Insertion order is preserved and
/// `clear()` returns values in reverse insertion order exactly like upstream.
pub struct DisposableList<T> {
    state: Arc<RwLock<DisposableListState<T>>>,
}

struct DisposableListState<T> {
    next_sn: u64,
    map: BTreeMap<u64, T>,
}

impl<T> Clone for DisposableList<T> {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
        }
    }
}

impl<T> Default for DisposableList<T> {
    fn default() -> Self {
        Self {
            state: Arc::new(RwLock::new(DisposableListState {
                next_sn: 0,
                map: BTreeMap::new(),
            })),
        }
    }
}

/// Removal handle returned by [`DisposableList::push`].
pub struct DisposableListEntry<T> {
    state: Arc<RwLock<DisposableListState<T>>>,
    sn: u64,
}

impl<T> DisposableListEntry<T> {
    /// Remove the inserted value. Returns whether it was still present.
    pub fn remove(&self) -> bool {
        self.state
            .write()
            .expect("disposable list poisoned")
            .map
            .remove(&self.sn)
            .is_some()
    }
}

impl<T> DisposableList<T> {
    pub fn len(&self) -> usize {
        self.state
            .read()
            .expect("disposable list poisoned")
            .map
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn push(&self, value: T) -> DisposableListEntry<T> {
        let mut state = self.state.write().expect("disposable list poisoned");
        state.next_sn += 1;
        let sn = state.next_sn;
        state.map.insert(sn, value);
        DisposableListEntry {
            state: self.state.clone(),
            sn,
        }
    }

    pub fn values(&self) -> Vec<T>
    where
        T: Clone,
    {
        self.state
            .read()
            .expect("disposable list poisoned")
            .map
            .values()
            .cloned()
            .collect()
    }

    /// Remove every value and yield them in reverse insertion order.
    ///
    /// The clone bound mirrors Rust ownership: upstream moves object references
    /// out of its map, while cloning an `Arc`/handle is the equivalent cheap
    /// reference copy for the types stored by Cordis.
    pub fn clear(&self) -> Vec<T>
    where
        T: Clone,
    {
        let mut state = self.state.write().expect("disposable list poisoned");
        let values: Vec<T> = state.map.values().cloned().collect();
        state.map.clear();
        values.into_iter().rev().collect()
    }
}

impl<T: PartialEq> DisposableList<T> {
    /// Delete one occurrence of `value`, matching upstream `delete(value)`.
    pub fn delete(&self, value: &T) -> bool {
        let mut state = self.state.write().expect("disposable list poisoned");
        let Some((sn, _)) = state
            .map
            .iter()
            .find(|(_, stored)| *stored == value)
            .map(|(sn, v)| (*sn, v))
        else {
            return false;
        };
        state.map.remove(&sn).is_some()
    }
}

/// Metadata used by traceable wrappers to rebind context and associated services.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tracker {
    pub associate: Option<String>,
    pub property: Option<String>,
    pub no_shadow: bool,
}

/// Stable keys corresponding to upstream `Symbol.for('cordis.*')` values.
///
/// They are intentionally strings rather than per-process generated symbols so
/// native plugins and persistence/diagnostics all observe one stable identity.
pub mod symbols {
    pub const SHADOW: &str = "cordis.shadow";
    pub const CALLER: &str = "cordis.caller";
    pub const RECEIVER: &str = "cordis.receiver";
    pub const ORIGINAL: &str = "cordis.original";
    pub const DECORATOR: &str = "cordis.decorator";
    pub const INIT_HOOKS: &str = "cordis.initHooks";
    pub const CHECK_PROTO: &str = "cordis.checkProto";
    pub const ROOT: &str = "cordis.root";
    pub const EFFECT: &str = "cordis.effect";
    pub const FILTER: &str = "cordis.filter";
    pub const ISOLATE: &str = "cordis.isolate";
    pub const INTERCEPT: &str = "cordis.intercept";
    pub const INIT: &str = "cordis.init";
    pub const CHECK: &str = "cordis.check";
    pub const INVOKE: &str = "cordis.invoke";
    pub const METADATA: &str = "cordis.metadata";
    pub const EXTEND: &str = "cordis.extend";
    pub const TRACKER: &str = "cordis.tracker";
    pub const MERGE_INTERCEPT: &str = "cordis.mergeIntercept";
    pub const RESOLVE_INTERCEPT: &str = "cordis.resolveIntercept";
}

/// Property key used by the explicit object model. JS symbol keys are stable
/// names in Rust, while string keys retain exact string semantics.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PropertyKey {
    String(String),
    Symbol(&'static str),
}

impl From<&str> for PropertyKey {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for PropertyKey {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

/// Property descriptor subset observable by the Cordis object utilities.
#[derive(Clone)]
pub struct PropertyDescriptor {
    pub value: Option<SharedAny>,
    pub writable: bool,
    pub enumerable: bool,
    pub configurable: bool,
}

impl fmt::Debug for PropertyDescriptor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PropertyDescriptor")
            .field("has_value", &self.value.is_some())
            .field("writable", &self.writable)
            .field("enumerable", &self.enumerable)
            .field("configurable", &self.configurable)
            .finish()
    }
}

impl Default for PropertyDescriptor {
    fn default() -> Self {
        Self {
            value: None,
            writable: true,
            enumerable: true,
            configurable: true,
        }
    }
}

/// Explicit prototype-chain node used in place of JavaScript object prototypes.
pub struct PrototypeNode {
    parent: Option<Arc<PrototypeNode>>,
    descriptors: RwLock<BTreeMap<PropertyKey, PropertyDescriptor>>,
}

impl PrototypeNode {
    pub fn new(parent: Option<Arc<PrototypeNode>>) -> Arc<Self> {
        Arc::new(Self {
            parent,
            descriptors: RwLock::new(BTreeMap::new()),
        })
    }

    pub fn parent(&self) -> Option<Arc<PrototypeNode>> {
        self.parent.clone()
    }

    pub fn define(&self, key: PropertyKey, descriptor: PropertyDescriptor) {
        self.descriptors
            .write()
            .expect("prototype poisoned")
            .insert(key, descriptor);
    }

    pub fn own_descriptor(&self, key: &PropertyKey) -> Option<PropertyDescriptor> {
        self.descriptors
            .read()
            .expect("prototype poisoned")
            .get(key)
            .cloned()
    }

    pub fn own_keys(&self) -> Vec<PropertyKey> {
        self.descriptors
            .read()
            .expect("prototype poisoned")
            .keys()
            .cloned()
            .collect()
    }
}

/// Whether a callable plugin shape should be constructed rather than called.
///
/// JavaScript derives this from function/prototype objects. Rust callables are
/// explicit about their activation shape, so this function reflects the
/// declaration carried by [`crate::units::u097b::registry::PluginKind`]. The
/// generator/async-generator exclusions from upstream are represented as
/// `false` before this function is called because Rust has no such callable
/// object kinds.
pub fn is_constructor(kind: crate::units::u097b::registry::PluginKind) -> bool {
    matches!(kind, crate::units::u097b::registry::PluginKind::Constructor)
}

/// Merge two explicit prototype chains while preserving descriptors from
/// `proto1`, following the recursive upstream algorithm.
pub fn join_prototype(
    proto1: Option<Arc<PrototypeNode>>,
    proto2: Option<Arc<PrototypeNode>>,
) -> Option<Arc<PrototypeNode>> {
    let proto1 = proto1?;
    let merged_parent = join_prototype(proto1.parent(), proto2);
    let result = PrototypeNode::new(merged_parent);
    for key in proto1.own_keys() {
        if let Some(descriptor) = proto1.own_descriptor(&key) {
            result.define(key, descriptor);
        }
    }
    Some(result)
}

/// Return true for non-null JSON objects and arrays. Function values are not
/// representable in `serde_json::Value`; native callable services are always
/// objects at this boundary.
pub fn is_object(value: &Value) -> bool {
    value.is_object() || value.is_array()
}

/// Find a property descriptor by walking an explicit prototype chain.
pub fn get_property_descriptor(
    target: &Arc<PrototypeNode>,
    prop: &PropertyKey,
) -> Option<PropertyDescriptor> {
    let mut proto = Some(target.clone());
    while let Some(node) = proto {
        if let Some(desc) = node.own_descriptor(prop) {
            return Some(desc);
        }
        proto = node.parent();
    }
    None
}

/// Snapshot equivalent of upstream `withProps`. JavaScript overlays are live
/// proxies; Rust exposes the same precedence as an explicit merged object.
/// `constructor` never shadows the target, matching the upstream trap.
pub fn with_props(target: &Value, props: Option<&Value>) -> Value {
    let Some(props) = props else {
        return target.clone();
    };
    let (Some(target_obj), Some(props_obj)) = (target.as_object(), props.as_object()) else {
        return target.clone();
    };
    let mut result = target_obj.clone();
    for (key, value) in props_obj {
        if key != "constructor" {
            result.insert(key.clone(), value.clone());
        }
    }
    Value::Object(result)
}

pub fn with_prop(target: &Value, prop: &str, value: Value) -> Value {
    let mut props = Map::new();
    props.insert(prop.to_owned(), value);
    with_props(target, Some(&Value::Object(props)))
}

/// Context-tracing wrapper. It is deliberately explicit: native Rust cannot
/// intercept arbitrary field access the way a JS proxy does, so consumers pass
/// this wrapper through the service boundary and unwrap at method boundaries.
#[derive(Clone)]
pub struct Traceable<T> {
    pub value: T,
    pub tracker: Tracker,
    pub def_site: Option<crate::units::u097a::Context>,
    pub use_site: crate::units::u097a::Context,
}

impl<T> Traceable<T> {
    pub fn new(
        value: T,
        tracker: Tracker,
        use_site: crate::units::u097a::Context,
        def_site: Option<crate::units::u097a::Context>,
    ) -> Self {
        Self {
            value,
            tracker,
            def_site,
            use_site,
        }
    }

    pub fn into_inner(self) -> T {
        self.value
    }
}

/// Attach a trace wrapper when a tracker is present; otherwise return no wrapper.
pub fn get_traceable<T>(
    ctx: crate::units::u097a::Context,
    value: T,
    tracker: Option<Tracker>,
) -> Option<Traceable<T>> {
    tracker.map(|tracker| Traceable::new(value, tracker, ctx.clone(), None))
}

/// Create a callable native service record. Calling is explicit in Rust rather
/// than a proxy `apply` trap: `invoke` is the implementation of
/// `symbols.invoke` and receives already-traced arguments by the caller.
pub struct CallableService {
    pub name: String,
    pub tracker: Tracker,
    invoke: Arc<dyn Fn(Vec<Value>) -> Value + Send + Sync>,
}

impl CallableService {
    pub fn new(
        name: impl Into<String>,
        tracker: Tracker,
        invoke: impl Fn(Vec<Value>) -> Value + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            name: name.into(),
            tracker,
            invoke: Arc::new(invoke),
        })
    }

    pub fn invoke(&self, args: Vec<Value>) -> Value {
        (self.invoke)(args)
    }
}

/// Create the upstream callable service object equivalent.
pub fn create_callable(
    name: impl Into<String>,
    tracker: Tracker,
    invoke: impl Fn(Vec<Value>) -> Value + Send + Sync + 'static,
) -> Arc<CallableService> {
    CallableService::new(name, tracker, invoke)
}

/// Captured stack information used for long-stack composition.
#[derive(Debug, Clone)]
pub struct StackInfo {
    pub offset: usize,
    pub stack: String,
}

impl StackInfo {
    pub fn capture(offset: usize) -> Self {
        Self {
            offset,
            stack: std::backtrace::Backtrace::force_capture().to_string(),
        }
    }
}

fn split_stack(stack: &str) -> Vec<String> {
    stack.lines().map(str::to_owned).collect()
}

/// Upstream `handleError` long-stack splice, expressed over mutable error
/// text. Returns the replacement stack when the inner frame is found.
pub fn compose_long_stack(
    info: &StackInfo,
    reason_stack: &str,
    outer_stack: &[String],
) -> Option<String> {
    let inner_lines = split_stack(&info.stack);
    let mut lines = split_stack(reason_stack);
    let needle = inner_lines.get(2)?;
    let mut index = lines.iter().position(|line| line == needle)?;
    if index < info.offset {
        index = 0;
    } else {
        index -= info.offset;
    }
    while index > 0 {
        if !lines[index - 1].ends_with(" (<anonymous>)") {
            break;
        }
        index -= 1;
    }
    lines.truncate(index);
    lines.extend(outer_stack.iter().cloned());
    Some(lines.join("\n"))
}

/// Error object carrying mutable stack text through the composition algorithm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposedError {
    pub message: String,
    pub stack: Option<String>,
}

impl ComposedError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            stack: None,
        }
    }

    pub fn with_stack(message: impl Into<String>, stack: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            stack: Some(stack.into()),
        }
    }
}

impl fmt::Display for ComposedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ComposedError {}

/// Upstream `handleError`: malformed errors become fresh outer errors; normal
/// errors have their async inner tail replaced by the captured outer frames.
pub fn handle_error(
    info: &StackInfo,
    mut reason: ComposedError,
    get_outer_stack: impl Fn() -> Vec<String>,
) -> ComposedError {
    let Some(reason_stack) = reason.stack.clone() else {
        let mut lines = vec![format!("Error: {}", reason.message)];
        lines.extend(get_outer_stack());
        reason.stack = Some(lines.join("\n"));
        return reason;
    };
    if let Some(stack) = compose_long_stack(info, &reason_stack, &get_outer_stack()) {
        reason.stack = Some(stack);
    }
    reason
}

/// Run a callback and splice outer call-site frames into thrown errors.
///
/// This is the synchronous half of upstream `composeError`; use
/// [`compose_error_async`] for the promise rejection path.
pub fn compose_error<T>(
    callback: impl FnOnce(&mut StackInfo) -> Result<T, ComposedError>,
    get_outer_stack: impl Fn() -> Vec<String>,
) -> Result<T, ComposedError> {
    let mut info = StackInfo::capture(1);
    match callback(&mut info) {
        Ok(value) => Ok(value),
        Err(reason) => Err(handle_error(&info, reason, get_outer_stack)),
    }
}

/// Async equivalent of upstream promise rejection composition.
pub async fn compose_error_async<T, Fut>(
    callback: impl FnOnce(&mut StackInfo) -> Fut,
    get_outer_stack: impl Fn() -> Vec<String>,
) -> Result<T, ComposedError>
where
    Fut: std::future::Future<Output = Result<T, ComposedError>>,
{
    let mut info = StackInfo::capture(1);
    match callback(&mut info).await {
        Ok(value) => Ok(value),
        Err(reason) => Err(handle_error(&info, reason, get_outer_stack)),
    }
}

/// Capture a lazy outer stack supplier. Rust exposes backtraces rather than JS
/// call-site frames; the `offset` contract and laziness are retained.
pub fn build_outer_stack(offset: usize) -> impl Fn() -> Vec<String> + Send + Sync + 'static {
    let stack = std::backtrace::Backtrace::force_capture().to_string();
    move || split_stack(&stack).into_iter().skip(3 + offset).collect()
}

/// Error text enhancement used by reflection traps: replace the first two
/// frames with the canonical `Error: message` first line.
pub fn enhance_error_stack(stack: &str, message: &str) -> String {
    let mut lines = split_stack(stack);
    let replacement = format!("Error: {message}");
    if lines.len() >= 2 {
        lines.splice(0..2, [replacement]);
    } else {
        lines.insert(0, replacement);
    }
    lines.join("\n")
}

const RESERVED_WORDS: [&str; 2] = ["prototype", "then"];

/// Mirror upstream special-property detection for string properties.
/// Symbol keys are always special and are represented by the `PropertyKey`
/// variant rather than by this function.
pub fn is_special_property(prop: &str) -> bool {
    RESERVED_WORDS.contains(&prop)
        || prop
            .parse::<i64>()
            .is_ok_and(|number| number.to_string() == prop)
        || prop.starts_with('_')
}

/// Shallow object merge used by the default service intercept merger.
pub fn merge_intercept_values(values: &[Value]) -> Value {
    let mut result = Map::new();
    for value in values {
        if let Some(object) = value.as_object() {
            for (key, value) in object {
                result.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(result)
}

static TRACE_ID: AtomicU64 = AtomicU64::new(0);

/// Allocate a process-local tracing identity for diagnostics.
pub fn next_trace_id() -> u64 {
    TRACE_ID.fetch_add(1, Ordering::Relaxed) + 1
}

/// JSON convenience used by tests and adapter implementations.
pub fn null_if_none(value: Option<Value>) -> Value {
    value.unwrap_or(Value::Null)
}

/// Convert an absent/present service value into the JS undefined-like boundary
/// used by generic diagnostics. Native typed access should stay in `Option`.
pub fn service_json_presence<T: Any + Send + Sync>(value: Option<Arc<T>>) -> Value {
    if value.is_some() {
        json!("<service>")
    } else {
        Value::Null
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_property_matches_upstream_rules() {
        assert!(is_special_property("prototype"));
        assert!(is_special_property("then"));
        assert!(is_special_property("0"));
        assert!(is_special_property("12"));
        assert!(is_special_property("_private"));
        assert!(!is_special_property("01"));
        assert!(!is_special_property("service"));
    }

    #[test]
    fn disposable_list_clears_reverse_order_and_deletes() {
        let list = DisposableList::default();
        list.push("a");
        list.push("b");
        list.push("c");
        assert!(list.delete(&"b"));
        assert!(!list.delete(&"b"));
        assert_eq!(list.clear(), vec!["c", "a"]);
        assert!(list.is_empty());
    }

    #[test]
    fn prototype_join_preserves_inner_descriptors() {
        let root = PrototypeNode::new(None);
        root.define("base".into(), PropertyDescriptor::default());
        let child = PrototypeNode::new(Some(root));
        child.define(
            "own".into(),
            PropertyDescriptor {
                writable: false,
                ..PropertyDescriptor::default()
            },
        );
        let merged = join_prototype(Some(child), None).unwrap();
        assert!(get_property_descriptor(&merged, &"own".into()).is_some());
        assert!(get_property_descriptor(&merged, &"base".into()).is_some());
        assert_eq!(
            get_property_descriptor(&merged, &"own".into())
                .unwrap()
                .writable,
            false
        );
    }

    #[test]
    fn props_shadow_except_constructor() {
        let target = json!({"a": 1, "constructor": "target"});
        let props = json!({"a": 2, "constructor": "props", "b": 3});
        assert_eq!(
            with_props(&target, Some(&props)),
            json!({"a": 2, "constructor": "target", "b": 3})
        );
    }

    #[test]
    fn long_stack_splices_at_inner_frame() {
        let info = StackInfo {
            offset: 0,
            stack: "first\nsecond\ninner-frame".into(),
        };
        let result = compose_long_stack(
            &info,
            "reason\nmiddle\ninner-frame\ntrailing",
            &["outer".into()],
        );
        assert_eq!(result, Some("reason\nmiddle\nouter".into()));
    }
}
