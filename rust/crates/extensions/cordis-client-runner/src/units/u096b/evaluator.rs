//! Browser-half closure-evaluation vocabulary, teaching redirects, and package
//! stylesheet ownership.
//!
//! The concrete JavaScript engine is isolated behind [`ClientHalfEvaluator`]
//! so the native runner never embeds a browser or React. A compatibility
//! engine can execute the exact legacy closure while this module owns the
//! behavior that is independent of that engine.

use crate::units::u096c::wire::{CordisDynamicPluginId, CordisErrorDetails};
use async_trait::async_trait;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicUsize, Ordering},
    },
};

const TIMER_REDIRECT: &str = "browser timer globals are unavailable in dynamic packages. Declare inject: ['timer'] on the returned plugin, query Client Service.listService for the exact API, and close over that plugin ctx. In React, create timers from an event handler or React.useEffect and return callback-form disposers from the effect cleanup.";

/// Where each withheld browser global sends the author instead.
pub fn dynamic_client_redirects() -> BTreeMap<&'static str, &'static str> {
    BTreeMap::from([
        ("setTimeout", TIMER_REDIRECT),
        ("setInterval", TIMER_REDIRECT),
        ("clearTimeout", TIMER_REDIRECT),
        ("clearInterval", TIMER_REDIRECT),
        (
            "fetch",
            "network belongs to the HOST half: register a handler there with harness.handle(method, fn) and call it here via host.call(method, args).",
        ),
        (
            "require",
            "modules cannot be imported here. React arrives as the `React` closure symbol; everything else goes through ctx services or host.call.",
        ),
    ])
}

/// Teaching trap message raised when a closure reaches a withheld global.
pub fn closure_trap_message(name: &str) -> Option<String> {
    dynamic_client_redirects()
        .get(name)
        .map(|redirect| format!("{name} is not available in a dynamic client half — {redirect}"))
}

/// Message appended to render crashes that name a withheld global without its redirect.
pub fn redirect_for_render_message(message: &str) -> Option<&'static str> {
    dynamic_client_redirects()
        .iter()
        .find(|(name, redirect)| message.contains(*name) && !message.contains(*redirect))
        .map(|(_, redirect)| *redirect)
}

/// The `harness` seat exists only host-side; any touch teaches the split.
pub fn harness_trap_message(property: &str) -> String {
    format!(
        "harness.{property} belongs to the HOST half (`code`): register handlers there with harness.handle(method, fn); the browser half calls them via host.call(method, args)."
    )
}

/// Package-owned stylesheet store. GPUI integration supplies a sink that turns
/// accepted CSS records into native style layers; this type still owns exact
/// insertion identity, counts, per-tag disposal, and unload cleanup.
pub struct DynamicCordisStyles {
    plugin_id: CordisDynamicPluginId,
    inner: Mutex<StyleInner>,
    next: AtomicUsize,
}

struct StyleInner {
    records: HashMap<usize, StyleRecord>,
    sink: Option<Arc<dyn DynamicStyleSink>>,
}

/// One live stylesheet contribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleRecord {
    /// Page-local insertion identity.
    pub id: usize,
    /// Owning Plugin ID stamped on the contribution.
    pub plugin_id: CordisDynamicPluginId,
    /// Raw CSS text.
    pub css: String,
}

/// Native UI sink for dynamic stylesheet layers.
pub trait DynamicStyleSink: Send + Sync {
    /// Install one stylesheet. The runner owns removal even if this fails;
    /// implementations report sink errors through their own UI diagnostics.
    fn insert(&self, record: &StyleRecord);

    /// Remove one previously installed stylesheet.
    fn remove(&self, id: usize);
}

impl DynamicCordisStyles {
    /// Create bookkeeping without a native sink (useful for headless protocol tests).
    pub fn new(plugin_id: CordisDynamicPluginId) -> Arc<Self> {
        Self::with_sink(plugin_id, None)
    }

    /// Create bookkeeping attached to a native stylesheet sink.
    pub fn with_sink(
        plugin_id: CordisDynamicPluginId,
        sink: Option<Arc<dyn DynamicStyleSink>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            plugin_id,
            inner: Mutex::new(StyleInner {
                records: HashMap::new(),
                sink,
            }),
            next: AtomicUsize::new(1),
        })
    }

    /// Inject one stylesheet, removed automatically on package unload.
    pub fn insert(self: &Arc<Self>, css: impl Into<String>) -> DynamicStyleInsertion {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let record = StyleRecord {
            id,
            plugin_id: self.plugin_id.clone(),
            css: css.into(),
        };
        let sink = {
            let mut inner = self.inner.lock().expect("dynamic styles poisoned");
            inner.records.insert(id, record.clone());
            inner.sink.clone()
        };
        if let Some(sink) = sink {
            sink.insert(&record);
        }
        DynamicStyleInsertion {
            id,
            styles: Arc::downgrade(self),
        }
    }

    /// Live tag count (load-report contribution summary).
    pub fn count(&self) -> usize {
        self.inner
            .lock()
            .expect("dynamic styles poisoned")
            .records
            .len()
    }

    /// Immutable live records in insertion order.
    pub fn records(&self) -> Vec<StyleRecord> {
        let mut records = self
            .inner
            .lock()
            .expect("dynamic styles poisoned")
            .records
            .values()
            .cloned()
            .collect::<Vec<_>>();
        records.sort_by_key(|record| record.id);
        records
    }

    /// Remove every tag this package still owns (unload path).
    pub fn dispose(&self) {
        let (records, sink) = {
            let mut inner = self.inner.lock().expect("dynamic styles poisoned");
            let records = inner.records.values().cloned().collect::<Vec<_>>();
            inner.records.clear();
            (records, inner.sink.clone())
        };
        if let Some(sink) = sink {
            for record in records {
                sink.remove(record.id);
            }
        }
    }

    fn remove(&self, id: usize) {
        let sink = {
            let mut inner = self.inner.lock().expect("dynamic styles poisoned");
            if inner.records.remove(&id).is_none() {
                return;
            }
            inner.sink.clone()
        };
        if let Some(sink) = sink {
            sink.remove(id);
        }
    }
}

/// Disposer for one stylesheet insertion. Calling [`Self::dispose`] removes
/// exactly that insertion early; dropping this handle without disposal does not
/// remove the package-owned style, matching JavaScript closure semantics.
pub struct DynamicStyleInsertion {
    id: usize,
    styles: Weak<DynamicCordisStyles>,
}

impl DynamicStyleInsertion {
    pub fn dispose(self) {
        if let Some(styles) = self.styles.upgrade() {
            styles.remove(self.id);
        }
    }
}

/// Host invocation callback supplied to one package closure.
pub type HostInvoke = Arc<
    dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = Result<Value, CordisErrorDetails>> + Send>>
        + Send
        + Sync,
>;

/// Error mirroring callback supplied to one package closure.
pub type NoteError = Arc<dyn Fn(String) + Send + Sync>;

/// Wiring used by a compatibility engine while evaluating one closure.
pub struct DynamicCordisClosureEnv {
    /// Route `host.call` to this package's host half over the wire.
    pub invoke: HostInvoke,
    /// Mirror one runtime error text into the load report.
    pub note_error: NoteError,
    /// Package style bookkeeping owned by the caller.
    pub styles: Arc<DynamicCordisStyles>,
}

/// The mountable plugin shape a closure must return.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicCordisEvaluatedPlugin {
    /// Optional plugin name; the runner overwrites it with the module id.
    pub name: Option<String>,
    /// Services the browser half declares.
    pub inject: Vec<String>,
    /// Whether the object form has an `apply(ctx, config)` method or the value
    /// itself is the function form.
    pub has_apply: bool,
    /// Whether the returned value was a function rather than an object.
    pub function_form: bool,
}

/// Whether one evaluated value is mountable, represented for engine integrations.
pub fn is_dynamic_cordis_plugin(plugin: &DynamicCordisEvaluatedPlugin) -> bool {
    plugin.function_form || plugin.has_apply
}

/// Exact diagnostic for a closure that completed with `undefined`.
pub fn undefined_return_message() -> &'static str {
    "client half returned `undefined` — did you forget `return`?\n  ✓ return (ctx) => { … }\n  ✓ return { name: '…', inject: ['slots'], apply(ctx) { … } }"
}

/// Exact diagnostic for any other non-plugin return value.
pub fn non_plugin_return_message() -> &'static str {
    "client half must `return` a plugin: a function, or an object with an `apply(ctx)` method"
}

/// Exact diagnostic for browser parse divergence.
pub fn parse_failure_message(engine_message: &str) -> String {
    format!(
        "client half failed to parse in this browser: {engine_message}\nThe browser half is plain JavaScript (no JSX, no TypeScript); build elements with React.createElement."
    )
}

/// Plugin object prepared by the JS compatibility engine. The concrete object
/// is intentionally opaque: the runtime backend and evaluator belong to the
/// same integration and downcast through `as_any`, while this runner owns the
/// lifecycle independent of engine details.
pub trait PreparedDynamicPlugin: Send + Sync {
    /// Services declared by the object form; the function form declares none.
    fn inject_names(&self) -> Vec<String>;

    /// Engine-owned dynamic type access for the runtime backend integration.
    fn as_any(&self) -> &dyn std::any::Any;
}

/// JavaScript compatibility evaluator seam.
#[async_trait]
pub trait ClientHalfEvaluator: Send + Sync {
    /// Evaluate one package's browser half and return the unguarded plugin.
    /// Implementations must enforce the closure traps and exact return-shape
    /// diagnostics documented by this module.
    async fn evaluate(
        &self,
        plugin_id: CordisDynamicPluginId,
        client_code: String,
        env: DynamicCordisClosureEnv,
    ) -> Result<Arc<dyn PreparedDynamicPlugin>, CordisErrorDetails>;
}

/// Stringify one console argument for the error mirror, preserving Error-like
/// messages when engines encode them as objects with a string `message`.
pub fn console_error_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::Object(object) => match object.get("message") {
            Some(Value::String(message)) => message.clone(),
            _ => serde_json::to_string(value)
                .unwrap_or_else(|_| "[unserializable console argument]".to_owned()),
        },
        Value::Array(_) => serde_json::to_string(value)
            .unwrap_or_else(|_| "[unserializable console argument]".to_owned()),
    }
}

/// Mirror console error arguments exactly, including the 500-character cap.
pub fn mirrored_console_error(args: &[Value]) -> String {
    args.iter()
        .map(console_error_text)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(500)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn redirects_and_trap_messages_are_exact() {
        assert!(
            closure_trap_message("fetch")
                .unwrap()
                .contains("network belongs to the HOST half")
        );
        assert!(harness_trap_message("handle").contains("belongs to the HOST half"));
        assert_eq!(
            redirect_for_render_message("window.setInterval is not defined"),
            Some(TIMER_REDIRECT)
        );
    }

    #[test]
    fn styles_insert_count_dispose() {
        let styles = DynamicCordisStyles::new("dyn".into());
        let first = styles.insert(".a {}");
        styles.insert(".b {}");
        assert_eq!(styles.count(), 2);
        first.dispose();
        assert_eq!(styles.count(), 1);
        assert_eq!(styles.records()[0].css, ".b {}");
        styles.dispose();
        assert_eq!(styles.count(), 0);
    }

    #[test]
    fn console_mirror_stringifies_and_caps() {
        assert_eq!(
            mirrored_console_error(&[json!({"message":"boom"}), json!("x")]),
            "boom x"
        );
        assert_eq!(mirrored_console_error(&[json!("x".repeat(600))]).len(), 500);
    }
}
