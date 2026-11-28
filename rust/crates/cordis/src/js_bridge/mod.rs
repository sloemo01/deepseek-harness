//! Versioned hybrid JavaScript compatibility bridge facade.
//!
//! Keeps the Rust core (`Runtime`, `Context`, `EffectBag`, `Waterfall`) native
//! while isolating legacy `cordis.yml` `!!js` evaluation and existing JS plugin
//! execution behind the replaceable [`JsBridge`] trait.

mod node_worker;
mod yaml_dialect;

pub use node_worker::{NodeJsBridge, NodeJsBridgeConfig};
pub use yaml_dialect::{
    JS_EXPR_KEY, contains_js_expr, is_js_expr, js_expr_node, parse_entry_yaml,
    stringify_entry_yaml, validate_entry_options,
};

use crate::{Context, ContextError, Plugin};
use dsh_prelude::{
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::{Map, Value},
    thiserror,
};
use std::{borrow::Cow, collections::BTreeMap, path::PathBuf, sync::Arc};

/// Current protocol version of the JS compatibility bridge facade.
pub const JS_BRIDGE_PROTOCOL_VERSION: u32 = 1;

/// Canonical Cordis service key under which a [`JsBridge`] handle is registered.
pub const JS_BRIDGE_SERVICE_KEY: &str = "cordis.jsBridge";

/// Version tag exposed by every [`JsBridge`] implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum JsBridgeVersion {
    V1,
}

impl JsBridgeVersion {
    pub const fn as_u32(self) -> u32 {
        match self {
            Self::V1 => JS_BRIDGE_PROTOCOL_VERSION,
        }
    }
}

/// 1-based source position inside a `cordis.yml` or patch document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLocation {
    pub filename: Option<String>,
    pub line: usize,
    pub column: usize,
}

impl std::fmt::Display for SourceLocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.filename {
            Some(file) => write!(f, "{file}:{}:{}", self.line, self.column),
            None => write!(f, "{}:{}", self.line, self.column),
        }
    }
}

/// One rejected entry option from [`validate_entry_options`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationIssue {
    pub message: String,
    pub path: Vec<String>,
}

/// Typed, structured failures produced by the JS compatibility bridge.
#[derive(Debug, thiserror::Error)]
pub enum JsBridgeError {
    #[error("JS compatibility bridge unavailable for {operation}: {reason}")]
    BridgeUnavailable {
        operation: &'static str,
        reason: String,
    },

    #[error("invalid cordis YAML: {message}")]
    YamlParse {
        message: String,
        location: Option<SourceLocation>,
    },

    #[error("invalid entry options ({} issue(s))", issues.len())]
    EntryValidation { issues: Vec<ValidationIssue> },

    #[error("failed to evaluate !!js expression `{expr}`: {message}")]
    ExpressionEval {
        expr: String,
        message: String,
        stack: Option<String>,
        location: Option<SourceLocation>,
    },

    #[error("cannot find plugin module `{specifier}`: {message}")]
    ModuleNotFound {
        specifier: String,
        message: String,
        location: Option<SourceLocation>,
    },

    #[error("failed to import plugin `{specifier}`: {message}")]
    PluginImport {
        specifier: String,
        message: String,
        stack: Option<String>,
    },

    #[error("plugin `{plugin_id}` ({specifier}) failed during apply: {message}")]
    PluginApply {
        plugin_id: String,
        specifier: String,
        message: String,
        stack: Option<String>,
    },

    #[error("plugin `{plugin_id}` failed during disposal: {message}")]
    PluginDispose { plugin_id: String, message: String },

    #[error("plugin `{plugin_id}` missing required service `{dependency}`")]
    MissingDependency {
        plugin_id: String,
        dependency: String,
    },

    #[error(transparent)]
    Context(#[from] ContextError),

    #[error("JS bridge transport error: {message}")]
    RuntimeTransport { message: String },
}

/// Result of evaluating a `!!js` expression, preserving JS `undefined`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum EvalValue {
    Undefined,
    Value(Value),
}

impl EvalValue {
    /// JavaScript `Boolean(value)` truthiness semantics for `disabled: !!js ...`.
    pub fn is_truthy(&self) -> bool {
        match self {
            Self::Undefined => false,
            Self::Value(Value::Null) => false,
            Self::Value(Value::Bool(b)) => *b,
            Self::Value(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
            Self::Value(Value::String(s)) => !s.is_empty(),
            Self::Value(Value::Array(_)) | Self::Value(Value::Object(_)) => true,
        }
    }

    pub fn into_json(self) -> Value {
        match self {
            Self::Undefined => Value::Null,
            Self::Value(v) => v,
        }
    }
}

/// Wrapper for JSON-serializable service values shared between Rust and JS plugins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsServiceValue(pub Value);

/// Evaluation scope supplied to `!!js` expressions and JS plugin `apply`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EvalScope {
    pub env: BTreeMap<String, String>,
    pub cwd: Option<PathBuf>,
    pub dsh_home: Option<PathBuf>,
    pub services: BTreeMap<String, Value>,
    pub service_names: Vec<String>,
}

impl EvalScope {
    pub fn new() -> Self {
        Self::default()
    }

    /// Snapshot all currently registered services on a native Rust [`Context`].
    ///
    /// Services published as [`JsServiceValue`] expose their JSON value; other
    /// native Rust services record their presence in `service_names` so
    /// expressions like `!!js "!ctx.get('profileContext')"` observe them.
    pub fn from_context(ctx: &Context) -> Self {
        let mut scope = Self::default();
        scope.merge_context(ctx);
        scope
    }

    pub fn merge_context(&mut self, ctx: &Context) {
        let names = ctx.service_names();
        for name in names {
            if !self.service_names.contains(&name) {
                self.service_names.push(name.clone());
            }
            if let Some(js_val) = ctx.get_str::<JsServiceValue>(&name) {
                self.services
                    .entry(name)
                    .or_insert_with(|| js_val.0.clone());
            }
        }
        self.service_names.sort();
        self.service_names.dedup();
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    pub fn with_dsh_home(mut self, home: impl Into<PathBuf>) -> Self {
        self.dsh_home = Some(home.into());
        self
    }

    pub fn with_service(mut self, name: impl Into<String>, value: Value) -> Self {
        let name = name.into();
        if !self.service_names.contains(&name) {
            self.service_names.push(name.clone());
        }
        self.services.insert(name, value);
        self
    }
}

/// Static metadata extracted when inspecting a JS plugin module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsPluginMetadata {
    pub specifier: String,
    pub resolved_name: String,
    pub declared_inject: Vec<String>,
    pub has_default_export: bool,
}

/// Configuration for loading and mounting one existing JS plugin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsPluginSpec {
    pub id: String,
    pub specifier: String,
    pub base_url: Option<String>,
    pub config: Value,
    pub disabled: Option<Value>,
    pub inject: Vec<String>,
}

impl JsPluginSpec {
    pub fn new(id: impl Into<String>, specifier: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            specifier: specifier.into(),
            base_url: None,
            config: Value::Object(Map::new()),
            disabled: None,
            inject: Vec::new(),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = Some(base_url.into());
        self
    }

    pub fn with_config(mut self, config: Value) -> Self {
        self.config = config;
        self
    }

    pub fn with_disabled(mut self, disabled: Value) -> Self {
        self.disabled = Some(disabled);
        self
    }

    pub fn with_inject(mut self, inject: Vec<String>) -> Self {
        self.inject = inject;
        self
    }
}

/// Structured log level captured from a JS plugin's `ctx.logger`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JsLogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

/// Structured log entry captured during JS plugin activation or disposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsLogRecord {
    pub level: JsLogLevel,
    pub message: String,
}

/// Result of activating one JS plugin inside the bridge backend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsActivation {
    pub activation_id: String,
    pub resolved_name: String,
    pub declared_inject: Vec<String>,
    pub provided_services: BTreeMap<String, Value>,
    pub effect_count: usize,
    pub logs: Vec<JsLogRecord>,
}

/// Outcome of disposing one JS plugin activation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsDisposeReport {
    pub disposed_effects: usize,
    pub errors: Vec<String>,
    pub logs: Vec<JsLogRecord>,
}

/// Versioned, replaceable boundary for legacy JS compatibility.
///
/// The Rust core depends only on this trait; concrete engines (such as
/// [`NodeJsBridge`] or [`DisabledJsBridge`]) remain isolated behind it.
#[async_trait]
pub trait JsBridge: Send + Sync {
    fn version(&self) -> JsBridgeVersion {
        JsBridgeVersion::V1
    }

    fn backend_name(&self) -> &'static str;

    /// Evaluate a single `!!js` expression against `scope`.
    async fn eval_expression(
        &self,
        expr: &str,
        scope: &EvalScope,
    ) -> Result<EvalValue, JsBridgeError>;

    /// Resolve and inspect a JS plugin module without running `apply`.
    async fn inspect_plugin(
        &self,
        specifier: &str,
        base_url: Option<&str>,
    ) -> Result<JsPluginMetadata, JsBridgeError>;

    /// Load and run a JS plugin's `apply(ctx, config)` (or default service class).
    ///
    /// On failure, the implementation must roll back any JS-side effects
    /// registered before the error.
    async fn activate_plugin(
        &self,
        spec: &JsPluginSpec,
        scope: &EvalScope,
    ) -> Result<JsActivation, JsBridgeError>;

    /// Dispose an active JS plugin, running its JS-side `ctx.effect` disposers LIFO.
    async fn dispose_plugin(&self, activation_id: &str) -> Result<JsDisposeReport, JsBridgeError>;

    /// Dispose any remaining activations and release backend resources.
    async fn shutdown(&self) -> Result<(), JsBridgeError>;
}

/// Native-only bridge implementation that fails loud whenever legacy JS is required.
#[derive(Debug, Default, Clone)]
pub struct DisabledJsBridge {
    reason: Option<String>,
}

impl DisabledJsBridge {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_reason(reason: impl Into<String>) -> Self {
        Self {
            reason: Some(reason.into()),
        }
    }

    fn unavailable(&self, operation: &'static str) -> JsBridgeError {
        JsBridgeError::BridgeUnavailable {
            operation,
            reason: self
                .reason
                .clone()
                .unwrap_or_else(|| "JavaScript compatibility bridge is disabled".to_owned()),
        }
    }
}

#[async_trait]
impl JsBridge for DisabledJsBridge {
    fn backend_name(&self) -> &'static str {
        "disabled"
    }

    async fn eval_expression(
        &self,
        _expr: &str,
        _scope: &EvalScope,
    ) -> Result<EvalValue, JsBridgeError> {
        Err(self.unavailable("eval_expression"))
    }

    async fn inspect_plugin(
        &self,
        _specifier: &str,
        _base_url: Option<&str>,
    ) -> Result<JsPluginMetadata, JsBridgeError> {
        Err(self.unavailable("inspect_plugin"))
    }

    async fn activate_plugin(
        &self,
        _spec: &JsPluginSpec,
        _scope: &EvalScope,
    ) -> Result<JsActivation, JsBridgeError> {
        Err(self.unavailable("activate_plugin"))
    }

    async fn dispose_plugin(&self, _activation_id: &str) -> Result<JsDisposeReport, JsBridgeError> {
        Ok(JsDisposeReport::default())
    }

    async fn shutdown(&self) -> Result<(), JsBridgeError> {
        Ok(())
    }
}

/// High-level facade for `cordis.yml` `!!js` interpolation, `disabled` evaluation,
/// and JS plugin execution.
#[derive(Clone)]
pub struct JsCompatFacade {
    bridge: Arc<dyn JsBridge>,
}

impl JsCompatFacade {
    pub fn new(bridge: Arc<dyn JsBridge>) -> Self {
        Self { bridge }
    }

    pub fn bridge(&self) -> &Arc<dyn JsBridge> {
        &self.bridge
    }

    pub fn version(&self) -> JsBridgeVersion {
        self.bridge.version()
    }

    /// Recursively evaluate `!!js` expression nodes inside `value`.
    ///
    /// Pure native values without any `!!js` nodes bypass the JS bridge completely.
    pub async fn interpolate_value(
        &self,
        value: &Value,
        scope: &EvalScope,
    ) -> Result<Value, JsBridgeError> {
        if !contains_js_expr(value) {
            return Ok(value.clone());
        }
        self.interpolate_inner(value, scope)
            .await
            .map(EvalValue::into_json)
    }

    fn interpolate_inner<'a>(
        &'a self,
        value: &'a Value,
        scope: &'a EvalScope,
    ) -> crate::BoxFuture<'a, Result<EvalValue, JsBridgeError>> {
        Box::pin(async move {
            if let Some(expr) = is_js_expr(value) {
                return self.bridge.eval_expression(expr, scope).await;
            }
            match value {
                Value::Array(items) => {
                    let mut out = Vec::with_capacity(items.len());
                    for item in items {
                        let resolved = self.interpolate_inner(item, scope).await?;
                        out.push(resolved.into_json());
                    }
                    Ok(EvalValue::Value(Value::Array(out)))
                }
                Value::Object(map) => {
                    let mut out = Map::with_capacity(map.len());
                    for (key, item) in map {
                        match self.interpolate_inner(item, scope).await? {
                            EvalValue::Undefined => {
                                // Match JSON/Schemastery semantics: undefined object fields are omitted.
                            }
                            EvalValue::Value(v) => {
                                out.insert(key.clone(), v);
                            }
                        }
                    }
                    Ok(EvalValue::Value(Value::Object(out)))
                }
                primitive => Ok(EvalValue::Value(primitive.clone())),
            }
        })
    }

    /// Evaluate an entry's `disabled` option (`bool` or `!!js` expression)
    /// matching `vendor/loader/src/config/entry.ts:_resolveDisabled`.
    pub async fn resolve_disabled(
        &self,
        disabled: Option<&Value>,
        scope: &EvalScope,
    ) -> Result<bool, JsBridgeError> {
        match disabled {
            None | Some(Value::Null) => Ok(false),
            Some(Value::Bool(flag)) => Ok(*flag),
            Some(node) if is_js_expr(node).is_some() => {
                let expr = is_js_expr(node).expect("checked js expr");
                let value = self.bridge.eval_expression(expr, scope).await?;
                Ok(value.is_truthy())
            }
            Some(_) => Err(JsBridgeError::EntryValidation {
                issues: vec![ValidationIssue {
                    message: "disabled must be a boolean".to_owned(),
                    path: vec!["disabled".to_owned()],
                }],
            }),
        }
    }
}

/// Native Cordis plugin that mounts a [`JsCompatFacade`] service onto a [`crate::Runtime`]
/// and shuts down its backend during runtime teardown (after all consumer JS plugins dispose).
pub struct JsBridgeProvider {
    facade: Arc<JsCompatFacade>,
}

impl JsBridgeProvider {
    pub fn new(bridge: Arc<dyn JsBridge>) -> Self {
        Self {
            facade: Arc::new(JsCompatFacade::new(bridge)),
        }
    }

    pub fn facade(&self) -> Arc<JsCompatFacade> {
        self.facade.clone()
    }
}

#[async_trait]
impl Plugin for JsBridgeProvider {
    fn name(&self) -> &'static str {
        "cordis-js-bridge-provider"
    }

    async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
        let bridge = self.facade.bridge().clone();
        ctx.effect(move || async move {
            if let Err(err) = bridge.shutdown().await {
                tracing::warn!(%err, "JS compatibility bridge shutdown failed");
            }
        })?;
        ctx.provide(JS_BRIDGE_SERVICE_KEY, self.facade.clone())?;
        Ok(())
    }
}

/// Adapter that mounts an existing JS plugin on a native Rust [`crate::Runtime`]
/// while preserving native rollback, service-collision, and LIFO disposal semantics.
pub struct JsBridgePlugin {
    spec: JsPluginSpec,
    scope_overrides: EvalScope,
    explicit_facade: Option<Arc<JsCompatFacade>>,
}

impl JsBridgePlugin {
    pub fn new(spec: JsPluginSpec) -> Self {
        Self {
            spec,
            scope_overrides: EvalScope::default(),
            explicit_facade: None,
        }
    }

    pub fn with_scope(mut self, scope: EvalScope) -> Self {
        self.scope_overrides = scope;
        self
    }

    pub fn with_facade(mut self, facade: Arc<JsCompatFacade>) -> Self {
        self.explicit_facade = Some(facade);
        self
    }

    fn resolve_facade(&self, ctx: &Context) -> Result<Arc<JsCompatFacade>, JsBridgeError> {
        if let Some(facade) = &self.explicit_facade {
            return Ok(facade.clone());
        }
        ctx.get::<JsCompatFacade>(JS_BRIDGE_SERVICE_KEY)
            .ok_or_else(|| JsBridgeError::BridgeUnavailable {
                operation: "mount_js_plugin",
                reason: format!(
                    "no `{JS_BRIDGE_SERVICE_KEY}` service is mounted on the Cordis runtime"
                ),
            })
    }
}

#[async_trait]
impl Plugin for JsBridgePlugin {
    fn name(&self) -> &'static str {
        "cordis-js-plugin"
    }

    fn display_name(&self) -> Cow<'_, str> {
        Cow::Owned(format!("{} ({})", self.spec.id, self.spec.specifier))
    }

    async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
        let facade = self.resolve_facade(ctx)?;
        let mut scope = self.scope_overrides.clone();
        scope.merge_context(ctx);

        // 1. Evaluate `disabled` against the loader/current context before importing.
        if facade
            .resolve_disabled(self.spec.disabled.as_ref(), &scope)
            .await?
        {
            return Ok(());
        }

        // 2. Enforce entry-declared injections against the native Rust Context.
        for dep in &self.spec.inject {
            if !ctx.has(dep) {
                return Err(JsBridgeError::MissingDependency {
                    plugin_id: self.spec.id.clone(),
                    dependency: dep.clone(),
                }
                .into());
            }
        }

        // 3. Inspect module metadata to verify module-declared injections before apply.
        let metadata = facade
            .bridge()
            .inspect_plugin(&self.spec.specifier, self.spec.base_url.as_deref())
            .await?;
        for dep in &metadata.declared_inject {
            if !ctx.has(dep) {
                return Err(JsBridgeError::MissingDependency {
                    plugin_id: self.spec.id.clone(),
                    dependency: dep.clone(),
                }
                .into());
            }
        }

        // 4. Interpolate `!!js` expressions inside plugin config after injections are verified.
        let interpolated_config = facade.interpolate_value(&self.spec.config, &scope).await?;
        let mut resolved_spec = self.spec.clone();
        resolved_spec.config = interpolated_config;

        // 5. Activate the JS plugin in the isolated bridge backend.
        let activation = facade
            .bridge()
            .activate_plugin(&resolved_spec, &scope)
            .await?;

        // 6. Register JS disposal immediately as a native Cordis effect BEFORE any fallible
        //    service publication, so collisions or later errors roll back the JS activation LIFO.
        let dispose_bridge = facade.bridge().clone();
        let activation_id = activation.activation_id.clone();
        ctx.effect(move || async move {
            if let Err(err) = dispose_bridge.dispose_plugin(&activation_id).await {
                tracing::error!(%err, "failed to dispose JS plugin activation");
            }
        })?;

        // 7. Publish JS-provided services onto the native Rust Context (rolls back on collision).
        for (service_key, value) in activation.provided_services {
            ctx.provide_dynamic(service_key, Arc::new(JsServiceValue(value)))?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use serde_json::json;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let nonce = COUNTER.fetch_add(1, Ordering::Relaxed);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("dsh-cordis-js-bridge-{label}-{ts}-{nonce}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn yaml_dialect_parses_double_bang_js_and_rejects_single_bang_js() {
        let doc = r#"
- id: capture
  name: ./capture.mjs
  disabled: !!js "!ctx.get('profileContext')"
  config:
    path: !!js dshHomePath('sessions')
    compression: !!js "process.env.DSH_SNAPSHOT === undefined ? 'zstd' : 'none'"
    literal: "hello"
    count: 42
"#;
        let parsed = parse_entry_yaml(doc).unwrap().expect("non-empty doc");
        let entries = parsed.as_array().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0]["disabled"],
            js_expr_node("!ctx.get('profileContext')")
        );
        assert_eq!(
            entries[0]["config"]["path"],
            js_expr_node("dshHomePath('sessions')")
        );
        assert!(validate_entry_options(&entries[0], true).is_empty());

        // Round-trip stringify keeps `!!js` verbatim without anchors.
        let dumped = stringify_entry_yaml(&parsed);
        assert!(dumped.contains("!!js"));
        let reparsed = parse_entry_yaml(&dumped).unwrap().unwrap();
        assert_eq!(reparsed, parsed);

        // `!js` (single exclamation) MUST be rejected.
        let single_bang = "- id: bad\n  name: ./a.mjs\n  config:\n    x: !js process.cwd()\n";
        let err = parse_entry_yaml(single_bang).unwrap_err();
        assert!(
            matches!(err, JsBridgeError::YamlParse { ref message, .. } if message.contains("!js")),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn entry_validation_allows_js_only_in_config_and_disabled() {
        let bad_name = json!({
            "id": "a",
            "name": js_expr_node("'./plugin.mjs'"),
        });
        let issues = validate_entry_options(&bad_name, true);
        assert!(issues.iter().any(|i| i.path == vec!["name"]));

        let bad_id = json!({
            "id": js_expr_node("'a'"),
            "name": "./plugin.mjs",
        });
        let issues = validate_entry_options(&bad_id, true);
        assert!(issues.iter().any(|i| i.path == vec!["id"]));

        let bad_isolate = json!({
            "id": "a",
            "name": "./plugin.mjs",
            "isolate": js_expr_node("{}"),
        });
        let issues = validate_entry_options(&bad_isolate, true);
        assert!(issues.iter().any(|i| i.path == vec!["isolate"]));
    }

    #[tokio::test]
    async fn disabled_bridge_passes_native_values_and_fails_loud_on_js() {
        let facade = JsCompatFacade::new(Arc::new(DisabledJsBridge::new()));
        let scope = EvalScope::new();

        // Native config without `!!js` succeeds without invoking the bridge.
        let plain = json!({ "host": "127.0.0.1", "port": 3080 });
        assert_eq!(
            facade.interpolate_value(&plain, &scope).await.unwrap(),
            plain
        );
        assert!(
            !facade
                .resolve_disabled(Some(&json!(false)), &scope)
                .await
                .unwrap()
        );
        assert!(
            facade
                .resolve_disabled(Some(&json!(true)), &scope)
                .await
                .unwrap()
        );

        // `!!js` expression fails loud with BridgeUnavailable.
        let with_js = json!({ "root": js_expr_node("dshHomePath('sessions')") });
        let err = facade
            .interpolate_value(&with_js, &scope)
            .await
            .unwrap_err();
        assert!(matches!(err, JsBridgeError::BridgeUnavailable { .. }));
    }

    #[tokio::test]
    async fn node_bridge_evaluates_cordis_js_expressions_and_disabled() {
        let bridge = Arc::new(NodeJsBridge::default());
        let facade = JsCompatFacade::new(bridge.clone());

        let scope = EvalScope::new()
            .with_dsh_home("/tmp/dsh-test-home")
            .with_cwd("/tmp/dsh-test-cwd")
            .with_env("DSH_PERMISSION_MODE", "danger-full-access")
            .with_service("webServer", json!({ "origin": "http://127.0.0.1:3080" }));

        let config = json!({
            "sessions": js_expr_node("dshHomePath('sessions')"),
            "state": js_expr_node("dshPath('state', 'capture')"),
            "cwd": js_expr_node("process.cwd()"),
            "mode": js_expr_node("process.env.DSH_PERMISSION_MODE ?? 'workspace-write'"),
            "unset": js_expr_node("process.env.DSH_DEFINITELY_UNSET_VAR_XYZ"),
            "origin": js_expr_node("ctx.webServer.origin"),
        });

        let resolved = facade.interpolate_value(&config, &scope).await.unwrap();
        assert_eq!(resolved["sessions"], "/tmp/dsh-test-home/sessions");
        assert_eq!(resolved["state"], "/tmp/dsh-test-home/state/capture");
        assert_eq!(resolved["cwd"], "/tmp/dsh-test-cwd");
        assert_eq!(resolved["mode"], "danger-full-access");
        assert!(resolved.get("unset").is_none());
        assert_eq!(resolved["origin"], "http://127.0.0.1:3080");

        // `disabled: !!js "!ctx.get('profileContext')"` is true when absent, false when present.
        let disabled_expr = js_expr_node("!ctx.get('profileContext')");
        assert!(
            facade
                .resolve_disabled(Some(&disabled_expr), &scope)
                .await
                .unwrap()
        );
        let scope_with_profile = scope.with_service("profileContext", json!({ "name": "web" }));
        assert!(
            !facade
                .resolve_disabled(Some(&disabled_expr), &scope_with_profile)
                .await
                .unwrap()
        );

        bridge.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn js_plugin_mounts_on_native_runtime_and_rolls_back_lifo_on_failure_and_shutdown() {
        let dir = temp_dir("lifecycle");
        let log_file = dir.join("events.log");

        // 1. A valid JS plugin that reads interpolated `!!js` config, provides a service,
        //    and registers two async `ctx.effect` disposers.
        fs::write(
            dir.join("capture.mjs"),
            format!(
                r#"
import {{ appendFileSync }} from 'node:fs';
const logPath = {log_path};
export const name = 'capture';
export function apply(ctx, config) {{
  ctx.provide('capturedPath', config.path);
  ctx.effect(() => async () => {{
    await Promise.resolve();
    appendFileSync(logPath, 'first\n');
  }});
  ctx.effect(() => async () => {{
    await Promise.resolve();
    appendFileSync(logPath, 'second\n');
  }});
}}
"#,
                log_path = serde_json::to_string(&log_file.to_string_lossy()).unwrap(),
            ),
        )
        .unwrap();

        // 2. A JS plugin that registers an effect then throws during async apply —
        //    its effect must roll back before `Runtime::mount` returns Err.
        fs::write(
            dir.join("failing.mjs"),
            format!(
                r#"
import {{ appendFileSync }} from 'node:fs';
const logPath = {log_path};
export async function apply(ctx) {{
  ctx.effect(() => () => appendFileSync(logPath, 'rollback-failing\n'));
  await Promise.resolve();
  throw new Error('async apply boom');
}}
"#,
                log_path = serde_json::to_string(&log_file.to_string_lossy()).unwrap(),
            ),
        )
        .unwrap();

        // 3. A JS plugin that tries to provide a service already owned by a native Rust plugin —
        //    its JS effect must roll back when `ctx.provide_dynamic` rejects with ServiceOccupied.
        fs::write(
            dir.join("collision.mjs"),
            format!(
                r#"
import {{ appendFileSync }} from 'node:fs';
const logPath = {log_path};
export function apply(ctx) {{
  ctx.effect(() => () => appendFileSync(logPath, 'rollback-collision\n'));
  ctx.provide('nativeOwned', 'hijack');
}}
"#,
                log_path = serde_json::to_string(&log_file.to_string_lossy()).unwrap(),
            ),
        )
        .unwrap();

        struct NativeOwner;
        #[async_trait]
        impl Plugin for NativeOwner {
            fn name(&self) -> &'static str {
                "native-owner"
            }
            async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
                ctx.provide("nativeOwned", Arc::new(99_u32))?;
                Ok(())
            }
        }

        let mut runtime = Runtime::new();
        runtime
            .mount(&JsBridgeProvider::new(Arc::new(NodeJsBridge::default())))
            .await
            .unwrap();
        runtime.mount(&NativeOwner).await.unwrap();

        let base_url = dir.to_string_lossy().into_owned();
        let capture = JsBridgePlugin::new(
            JsPluginSpec::new("capture", "./capture.mjs")
                .with_base_url(base_url.clone())
                .with_config(json!({ "path": js_expr_node("dshHomePath('sessions')") })),
        )
        .with_scope(EvalScope::new().with_dsh_home("/tmp/dsh-home-lifecycle"));

        runtime.mount(&capture).await.unwrap();
        let captured = runtime
            .get_str::<JsServiceValue>("capturedPath")
            .expect("JS service published onto native runtime");
        assert_eq!(captured.0, json!("/tmp/dsh-home-lifecycle/sessions"));

        // Failing JS plugin rolls back its JS effect and leaves runtime intact.
        let failing = JsBridgePlugin::new(
            JsPluginSpec::new("failing", "./failing.mjs").with_base_url(base_url.clone()),
        );
        assert!(runtime.mount(&failing).await.is_err());

        // Colliding JS plugin rolls back its JS effect and preserves native service.
        let collision = JsBridgePlugin::new(
            JsPluginSpec::new("collision", "./collision.mjs").with_base_url(base_url.clone()),
        );
        assert!(runtime.mount(&collision).await.is_err());
        assert_eq!(*runtime.get::<u32>("nativeOwned").unwrap(), 99);

        // Missing module fails with ModuleNotFound.
        let missing = JsBridgePlugin::new(
            JsPluginSpec::new("missing", "./does-not-exist.mjs").with_base_url(base_url),
        );
        let missing_err = runtime.mount(&missing).await.unwrap_err();
        let bridge_err = missing_err
            .downcast_ref::<JsBridgeError>()
            .expect("typed JsBridgeError");
        assert!(matches!(bridge_err, JsBridgeError::ModuleNotFound { .. }));

        // Runtime shutdown unwinds capture's effects LIFO before shutting down the Node worker.
        runtime.shutdown().await;

        let events = fs::read_to_string(&log_file).unwrap();
        let lines: Vec<&str> = events.lines().collect();
        assert_eq!(
            lines,
            vec!["rollback-failing", "rollback-collision", "second", "first"]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn yaml_dialect_rejects_non_scalar_js_unknown_tags_and_handles_empty_doc() {
        assert_eq!(parse_entry_yaml("").unwrap(), None);
        assert_eq!(parse_entry_yaml("   \n# comment\n").unwrap(), None);

        let non_scalar = "- id: bad\n  name: ./a.mjs\n  config: !!js\n    a: 1\n";
        let err = parse_entry_yaml(non_scalar).unwrap_err();
        assert!(matches!(err, JsBridgeError::YamlParse { .. }), "{err:?}");

        let unknown_tag = "- id: bad\n  name: ./a.mjs\n  config:\n    x: !custom 123\n";
        let err = parse_entry_yaml(unknown_tag).unwrap_err();
        assert!(matches!(err, JsBridgeError::YamlParse { .. }), "{err:?}");
    }

    #[tokio::test]
    async fn js_plugin_honors_disabled_inject_default_class_and_stdout_isolation() {
        let dir = temp_dir("semantics");

        // Plugin with declared `inject` and `console.log` noise.
        fs::write(
            dir.join("needs-profile.mjs"),
            r#"
export const name = 'needs-profile';
export const inject = ['profileContext'];
export function apply(ctx, config) {
  console.log('noisy plugin stdout that must not corrupt bridge framing');
  ctx.provide('profileSeen', Boolean(ctx.get('profileContext')));
  ctx.provide('greeting', config.greeting);
}
"#,
        )
        .unwrap();

        // Default-exported class plugin (service style).
        fs::write(
            dir.join("class-service.mjs"),
            r#"
export default class DemoService {
  static name = 'demo-service';
  constructor(ctx, config) {
    ctx.provide('demoService', { label: config.label });
  }
}
"#,
        )
        .unwrap();

        let base_url = dir.to_string_lossy().into_owned();
        let mut runtime = Runtime::new();
        runtime
            .mount(&JsBridgeProvider::new(Arc::new(NodeJsBridge::default())))
            .await
            .unwrap();

        // 1. `disabled: !!js "!ctx.get('profileContext')"` skips mounting when native service is absent.
        let skipped = JsBridgePlugin::new(
            JsPluginSpec::new("gated", "./does-not-even-exist.mjs")
                .with_base_url(base_url.clone())
                .with_disabled(js_expr_node("!ctx.get('profileContext')")),
        );
        runtime.mount(&skipped).await.unwrap();

        // 2. Missing declared `inject` fails loud with MissingDependency.
        let missing_dep = JsBridgePlugin::new(
            JsPluginSpec::new("needs-profile", "./needs-profile.mjs")
                .with_base_url(base_url.clone()),
        );
        let err = runtime.mount(&missing_dep).await.unwrap_err();
        assert!(matches!(
            err.downcast_ref::<JsBridgeError>(),
            Some(JsBridgeError::MissingDependency { dependency, .. }) if dependency == "profileContext"
        ));

        // 3. Invalid `!!js` expression in config fails with ExpressionEval.
        let bad_expr = JsBridgePlugin::new(
            JsPluginSpec::new("class-service", "./class-service.mjs")
                .with_base_url(base_url.clone())
                .with_config(json!({ "label": js_expr_node("JSON.parse('invalid')") })),
        );
        let err = runtime.mount(&bad_expr).await.unwrap_err();
        assert!(matches!(
            err.downcast_ref::<JsBridgeError>(),
            Some(JsBridgeError::ExpressionEval { .. })
        ));

        // 4. Mount a native Rust `profileContext` service; now `needs-profile` succeeds.
        struct NativeProfileContext;
        #[async_trait]
        impl Plugin for NativeProfileContext {
            fn name(&self) -> &'static str {
                "profile-context"
            }
            async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
                ctx.provide("profileContext", Arc::new(42_u32))?;
                Ok(())
            }
        }
        runtime.mount(&NativeProfileContext).await.unwrap();

        let ok_plugin = JsBridgePlugin::new(
            JsPluginSpec::new("needs-profile", "./needs-profile.mjs")
                .with_base_url(base_url.clone())
                .with_disabled(js_expr_node("!ctx.get('profileContext')"))
                .with_config(json!({ "greeting": "hi" })),
        );
        runtime.mount(&ok_plugin).await.unwrap();
        assert_eq!(
            runtime.get_str::<JsServiceValue>("profileSeen").unwrap().0,
            json!(true)
        );
        assert_eq!(
            runtime.get_str::<JsServiceValue>("greeting").unwrap().0,
            json!("hi")
        );

        // 5. Default-exported class plugin activates cleanly.
        let class_plugin = JsBridgePlugin::new(
            JsPluginSpec::new("class-service", "./class-service.mjs")
                .with_base_url(base_url)
                .with_config(json!({ "label": "native-compat" })),
        );
        runtime.mount(&class_plugin).await.unwrap();
        assert_eq!(
            runtime.get_str::<JsServiceValue>("demoService").unwrap().0,
            json!({ "label": "native-compat" })
        );

        runtime.shutdown().await;
        let _ = fs::remove_dir_all(&dir);
    }
}
