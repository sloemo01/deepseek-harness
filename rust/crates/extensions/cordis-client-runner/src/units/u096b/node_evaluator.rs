//! Persistent Node.js compatibility worker for legacy dynamic client halves.
//!
//! This is deliberately narrow: it exists only to evaluate legacy dynamic
//! package source and expose buffered activation operations to the native Rust
//! runtime. GPUI rendering, orchestration, persistence, tool execution, and the
//! product UI remain native Rust.

use crate::units::u096b::evaluator::{
    ClientHalfEvaluator, DynamicCordisClosureEnv, DynamicCordisEvaluatedPlugin,
    DynamicCordisStyles, HostInvoke, NoteError, PreparedDynamicPlugin,
};
use crate::units::u096c::wire::{CordisDynamicPluginId, CordisErrorDetails};
use async_trait::async_trait;
use serde_json::Value;
use std::{
    collections::HashMap,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin},
    sync::{OnceCell, oneshot},
};

const WORKER_SOURCE: &str = include_str!("node_dynamic_worker.js");

/// Configuration of the narrow JavaScript compatibility process.
#[derive(Debug, Clone)]
pub struct NodeDynamicEvaluatorConfig {
    /// Node executable. Deployments that do not install legacy compatibility
    /// can point this at nothing and receive loud bridge-unavailable errors.
    pub node_executable: String,
}

impl Default for NodeDynamicEvaluatorConfig {
    fn default() -> Self {
        Self {
            node_executable: "node".to_owned(),
        }
    }
}

type PendingRequests = Mutex<HashMap<u64, oneshot::Sender<Value>>>;
type CallbackMap<T> = Mutex<HashMap<String, T>>;

struct WorkerState {
    stdin: tokio::sync::Mutex<ChildStdin>,
    pending: PendingRequests,
    invokers: CallbackMap<HostInvoke>,
    note_errors: CallbackMap<NoteError>,
    styles: CallbackMap<Arc<DynamicCordisStyles>>,
    style_insertions:
        Mutex<HashMap<(String, String), crate::units::u096b::evaluator::DynamicStyleInsertion>>,
    next_request: AtomicU64,
}

/// Live worker process handle. Dropping it terminates the child.
pub struct NodeDynamicWorker {
    state: Arc<WorkerState>,
    child: Mutex<Option<Child>>,
}

impl NodeDynamicWorker {
    async fn spawn(config: &NodeDynamicEvaluatorConfig) -> Result<Arc<Self>, CordisErrorDetails> {
        let mut child = tokio::process::Command::new(&config.node_executable)
            .arg("-e")
            .arg(WORKER_SOURCE)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                CordisErrorDetails::new(format!(
                    "JavaScript compatibility bridge unavailable for dynamic client halves: failed to start `{}`: {error}",
                    config.node_executable
                ))
            })?;
        let stdin = child.stdin.take().ok_or_else(|| {
            CordisErrorDetails::new("JavaScript compatibility worker stdin is unavailable")
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            CordisErrorDetails::new("JavaScript compatibility worker stdout is unavailable")
        })?;
        let state = Arc::new(WorkerState {
            stdin: tokio::sync::Mutex::new(stdin),
            pending: Mutex::new(HashMap::new()),
            invokers: Mutex::new(HashMap::new()),
            note_errors: Mutex::new(HashMap::new()),
            styles: Mutex::new(HashMap::new()),
            style_insertions: Mutex::new(HashMap::new()),
            next_request: AtomicU64::new(1),
        });
        let reader_state = state.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            loop {
                match lines.next_line().await {
                    Ok(Some(line)) => handle_worker_line(&reader_state, &line).await,
                    Ok(None) => break,
                    Err(_) => break,
                }
            }
            // Dropping every sender makes pending requests resolve as transport
            // failure instead of hanging after worker exit.
            reader_state
                .pending
                .lock()
                .expect("node bridge pending poisoned")
                .clear();
        });
        Ok(Arc::new(Self {
            state,
            child: Mutex::new(Some(child)),
        }))
    }

    async fn write_message(
        state: &Arc<WorkerState>,
        message: &Value,
    ) -> Result<(), CordisErrorDetails> {
        let mut encoded = serde_json::to_vec(message).map_err(|error| {
            CordisErrorDetails::new(format!("failed to encode JS bridge message: {error}"))
        })?;
        encoded.push(b'\n');
        let mut stdin = state.stdin.lock().await;
        stdin.write_all(&encoded).await.map_err(|error| {
            CordisErrorDetails::new(format!(
                "JavaScript compatibility bridge transport error: {error}"
            ))
        })?;
        stdin.flush().await.map_err(|error| {
            CordisErrorDetails::new(format!(
                "JavaScript compatibility bridge transport error: {error}"
            ))
        })
    }

    async fn request(
        state: &Arc<WorkerState>,
        message: Value,
    ) -> Result<Value, CordisErrorDetails> {
        let id = state.next_request.fetch_add(1, Ordering::Relaxed);
        Self::request_with_id(state, id, message).await
    }

    async fn request_with_id(
        state: &Arc<WorkerState>,
        id: u64,
        mut message: Value,
    ) -> Result<Value, CordisErrorDetails> {
        message
            .as_object_mut()
            .expect("worker requests are objects")
            .insert("id".to_owned(), Value::Number(serde_json::Number::from(id)));
        let (sender, receiver) = oneshot::channel();
        state
            .pending
            .lock()
            .expect("node bridge pending poisoned")
            .insert(id, sender);
        Self::write_message(state, &message).await?;
        let response = receiver.await.map_err(|_| {
            CordisErrorDetails::new("JavaScript compatibility worker exited before answering")
        })?;
        if response.get("ok").and_then(Value::as_bool) == Some(true) {
            return Ok(response);
        }
        Err(CordisErrorDetails {
            message: response
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("JavaScript compatibility worker request failed")
                .to_owned(),
            stack: response
                .get("stack")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }

    async fn request_value(&self, message: Value) -> Result<Value, CordisErrorDetails> {
        Self::request(&self.state, message).await
    }

    async fn request_value_with_id(
        &self,
        id: u64,
        message: Value,
    ) -> Result<Value, CordisErrorDetails> {
        Self::request_with_id(&self.state, id, message).await
    }

    fn insert_evaluation_callbacks(
        &self,
        key: &str,
        invoke: HostInvoke,
        note_error: NoteError,
        styles: Arc<DynamicCordisStyles>,
    ) {
        self.state
            .invokers
            .lock()
            .expect("node bridge invokers poisoned")
            .insert(key.to_owned(), invoke);
        self.state
            .note_errors
            .lock()
            .expect("node bridge error mirrors poisoned")
            .insert(key.to_owned(), note_error);
        self.state
            .styles
            .lock()
            .expect("node bridge styles poisoned")
            .insert(key.to_owned(), styles);
    }

    async fn unload_plugin(&self, key: &str) {
        let _ = self
            .request_value(serde_json::json!({
                "type": "unload",
                "pluginKey": key,
            }))
            .await;
        self.state
            .invokers
            .lock()
            .expect("node bridge invokers poisoned")
            .remove(key);
        self.state
            .note_errors
            .lock()
            .expect("node bridge error mirrors poisoned")
            .remove(key);
        self.state
            .styles
            .lock()
            .expect("node bridge styles poisoned")
            .remove(key);
    }

    /// Gracefully shut the worker down; failure falls back to process termination.
    pub async fn shutdown(&self) {
        let _ = self
            .request_value(serde_json::json!({"type":"shutdown"}))
            .await;
        if let Some(mut child) = self
            .child
            .lock()
            .expect("node bridge child poisoned")
            .take()
        {
            let _ = child.kill().await;
        }
    }
}

impl Drop for NodeDynamicWorker {
    fn drop(&mut self) {
        if let Some(mut child) = self
            .child
            .lock()
            .expect("node bridge child poisoned")
            .take()
        {
            let _ = child.start_kill();
        }
    }
}

async fn handle_worker_line(state: &Arc<WorkerState>, line: &str) {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        tracing::error!("[cordis-client-runner] invalid JS bridge worker line");
        return;
    };
    match message.get("type").and_then(Value::as_str) {
        Some("response") => {
            if let Some(id) = message.get("id").and_then(Value::as_u64) {
                if let Some(sender) = state
                    .pending
                    .lock()
                    .expect("node bridge pending poisoned")
                    .remove(&id)
                {
                    let _ = sender.send(message);
                }
            }
        }
        Some("hostCall") => {
            let key = message
                .get("key")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let id = message
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let method = message
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let args = message.get("args").cloned().unwrap_or(Value::Null);
            let invoker = state
                .invokers
                .lock()
                .expect("node bridge invokers poisoned")
                .get(&key)
                .cloned();
            if let Some(invoker) = invoker {
                let state = state.clone();
                tokio::spawn(async move {
                    let response = match invoker(method, args).await {
                        Ok(value) => serde_json::json!({
                            "type":"hostResult",
                            "id":id,
                            "ok":true,
                            "value":value,
                        }),
                        Err(error) => serde_json::json!({
                            "type":"hostResult",
                            "id":id,
                            "ok":false,
                            "message":error.message,
                            "stack":error.stack,
                        }),
                    };
                    let _ = NodeDynamicWorker::write_message(&state, &response).await;
                });
            }
        }
        Some("consoleError") => {
            let key = message.get("key").and_then(Value::as_str).unwrap_or("");
            let text = message
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if let Some(note) = state
                .note_errors
                .lock()
                .expect("node bridge error mirrors poisoned")
                .get(key)
            {
                note(text);
            }
        }
        Some("styleInsert") => {
            let key = message
                .get("key")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let id = message
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let css = message
                .get("css")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let styles = state
                .styles
                .lock()
                .expect("node bridge styles poisoned")
                .get(&key)
                .cloned();
            if let Some(styles) = styles {
                let insertion = styles.insert(css);
                state
                    .style_insertions
                    .lock()
                    .expect("node bridge style insertions poisoned")
                    .insert((key, id), insertion);
            }
        }
        Some("styleRemove") => {
            let key = message
                .get("key")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let id = message
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if let Some(insertion) = state
                .style_insertions
                .lock()
                .expect("node bridge style insertions poisoned")
                .remove(&(key, id))
            {
                insertion.dispose();
            }
        }
        Some("protocolError") => {
            tracing::error!(
                "[cordis-client-runner] JS bridge protocol error: {}",
                message
                    .get("message")
                    .and_then(|value| value.as_str())
                    .unwrap_or("unknown")
            );
        }
        _ => {}
    }
}

/// JavaScript evaluator backed by one persistent narrow Node worker.
pub struct NodeClientHalfEvaluator {
    config: NodeDynamicEvaluatorConfig,
    worker: OnceCell<Result<Arc<NodeDynamicWorker>, CordisErrorDetails>>,
}

impl NodeClientHalfEvaluator {
    pub fn new(config: NodeDynamicEvaluatorConfig) -> Self {
        Self {
            config,
            worker: OnceCell::new(),
        }
    }

    async fn worker(&self) -> Result<Arc<NodeDynamicWorker>, CordisErrorDetails> {
        self.worker
            .get_or_init(|| NodeDynamicWorker::spawn(&self.config))
            .await
            .clone()
    }
}

#[async_trait]
impl ClientHalfEvaluator for NodeClientHalfEvaluator {
    async fn evaluate(
        &self,
        plugin_id: CordisDynamicPluginId,
        client_code: String,
        env: DynamicCordisClosureEnv,
    ) -> Result<Arc<dyn PreparedDynamicPlugin>, CordisErrorDetails> {
        let worker = self.worker().await?;
        let id = worker.state.next_request.fetch_add(1, Ordering::Relaxed);
        let key = format!("eval-{id}");
        worker.insert_evaluation_callbacks(&key, env.invoke, env.note_error, env.styles);
        let response = worker
            .request_value_with_id(
                id,
                serde_json::json!({
                    "type": "evaluate",
                    "pluginId": plugin_id.as_str(),
                    "code": client_code,
                }),
            )
            .await;
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                worker.unload_plugin(&key).await;
                return Err(error);
            }
        };
        let plugin = response.get("plugin").cloned().ok_or_else(|| {
            CordisErrorDetails::new("JS bridge omitted evaluated plugin metadata")
        })?;
        let metadata = DynamicCordisEvaluatedPlugin {
            name: plugin
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned),
            inject: plugin
                .get("inject")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
            has_apply: plugin
                .get("hasApply")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            function_form: plugin
                .get("functionForm")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        };
        Ok(Arc::new(NodePreparedPlugin {
            worker,
            key,
            metadata,
        }))
    }
}

/// Concrete evaluated plugin retained inside the JS compatibility worker.
#[derive(Clone)]
pub struct NodePreparedPlugin {
    worker: Arc<NodeDynamicWorker>,
    key: String,
    metadata: DynamicCordisEvaluatedPlugin,
}

impl NodePreparedPlugin {
    /// Worker key of this exact evaluated package.
    pub fn plugin_key(&self) -> &str {
        &self.key
    }

    /// Static metadata extracted after evaluation.
    pub fn metadata(&self) -> &DynamicCordisEvaluatedPlugin {
        &self.metadata
    }

    /// Apply the retained plugin with JSON-described service objects. Buffered
    /// operations are returned for the native runtime backend to validate,
    /// rewrite, and seat through the guard.
    pub async fn apply(
        &self,
        activation_id: impl Into<String>,
        config: Value,
        services: Value,
    ) -> Result<NodeApplyReport, CordisErrorDetails> {
        let activation_id = activation_id.into();
        let response = self
            .worker
            .request_value(serde_json::json!({
                "type":"apply",
                "pluginKey":self.key,
                "activationId":activation_id,
                "inject":self.metadata.inject,
                "config":config,
                "services":services,
            }))
            .await?;
        let report = response
            .get("report")
            .cloned()
            .ok_or_else(|| CordisErrorDetails::new("JS bridge omitted activation report"))?;
        Ok(NodeApplyReport {
            operations: report
                .get("operations")
                .cloned()
                .unwrap_or(Value::Array(vec![])),
            effect_count: report
                .get("effectCount")
                .and_then(Value::as_u64)
                .unwrap_or_default() as usize,
            listener_count: report
                .get("listenerCount")
                .and_then(Value::as_u64)
                .unwrap_or_default() as usize,
            activation_id,
        })
    }

    /// Dispose one activation's JavaScript-side effects, LIFO.
    pub async fn dispose_activation(
        &self,
        activation_id: &str,
    ) -> Result<NodeDisposeReport, CordisErrorDetails> {
        let response = self
            .worker
            .request_value(serde_json::json!({
                "type":"dispose",
                "activationId":activation_id,
            }))
            .await?;
        let report = response.get("report").cloned().unwrap_or(Value::Null);
        Ok(NodeDisposeReport {
            disposed_effects: report
                .get("disposedEffects")
                .and_then(Value::as_u64)
                .unwrap_or_default() as usize,
            errors: report
                .get("errors")
                .and_then(Value::as_array)
                .map(|errors| {
                    errors
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    /// Release the retained closure/plugin object inside the worker.
    pub async fn unload(&self) {
        self.worker.unload_plugin(&self.key).await;
    }
}

impl PreparedDynamicPlugin for NodePreparedPlugin {
    fn inject_names(&self) -> Vec<String> {
        self.metadata.inject.clone()
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Buffered activation operations and lifecycle counts returned by the worker.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeApplyReport {
    /// Ordered legacy operations: slot/factory registrations, service provides,
    /// and theme overrides. The native backend owns authoritative validation.
    pub operations: Value,
    pub effect_count: usize,
    pub listener_count: usize,
    pub activation_id: String,
}

/// Result of disposing JS-side activation effects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeDisposeReport {
    pub disposed_effects: usize,
    pub errors: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn node_evaluator_reports_non_plugin_returns() {
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let evaluator = NodeClientHalfEvaluator::new(NodeDynamicEvaluatorConfig::default());
        let styles = DynamicCordisStyles::new("dyn".into());
        let error = evaluator
            .evaluate(
                "dyn".into(),
                "return 42".to_owned(),
                DynamicCordisClosureEnv {
                    invoke: Arc::new(|_method, _args| Box::pin(async { Ok(Value::Null) })),
                    note_error: Arc::new(|_| {}),
                    styles,
                },
            )
            .await
            .err()
            .expect("non-plugin source must fail");
        assert!(error.message.contains("must `return` a plugin"));
    }

    #[tokio::test]
    async fn node_evaluator_extracts_object_plugin_metadata() {
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let evaluator = NodeClientHalfEvaluator::new(NodeDynamicEvaluatorConfig::default());
        let styles = DynamicCordisStyles::new("dyn".into());
        let plugin = evaluator
            .evaluate(
                "dyn".into(),
                "return { name: 'x', inject: ['slots'], apply(ctx) {} }".to_owned(),
                DynamicCordisClosureEnv {
                    invoke: Arc::new(|_method, _args| Box::pin(async { Ok(Value::Null) })),
                    note_error: Arc::new(|_| {}),
                    styles,
                },
            )
            .await
            .unwrap();
        assert_eq!(plugin.inject_names(), ["slots"]);
        let concrete = plugin
            .as_any()
            .downcast_ref::<NodePreparedPlugin>()
            .unwrap();
        concrete.unload().await;
    }
}
