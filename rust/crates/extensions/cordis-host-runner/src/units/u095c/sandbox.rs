//! Host-half JavaScript sandbox support.
//!
//! Rust cannot execute the JavaScript body of a dynamic Cordis package in-process. The native
//! implementation therefore isolates that execution in the same kind of versioned Node.js
//! compatibility process used by the Cordis migration substrate, while keeping lifecycle,
//! wire state, validation, and invocation routing in Rust. The JavaScript side still evaluates
//! in a fresh `node:vm` realm with the tagged console, encoding primitives, Node-API traps,
//! dual-realm `instanceof` patch, and the sandbox context facade required by the TypeScript
//! oracle.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write as IoWrite;
use std::process::{Command as StdCommand, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use dsh_prelude::tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{Mutex, broadcast, oneshot},
};

use super::types::CordisErrorDetails;

/// Which source half is being parsed or evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxHalf {
    Host,
    Client,
}

impl SandboxHalf {
    pub const fn argument_name(self) -> &'static str {
        match self {
            Self::Host => "code.host",
            Self::Client => "code.client",
        }
    }
}

/// JavaScript error fields transported back to Rust.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JavaScriptError {
    #[serde(default)]
    pub name: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
}

impl JavaScriptError {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            name: "Error".into(),
            message: message.into(),
            stack: None,
        }
    }

    pub fn details(&self) -> CordisErrorDetails {
        CordisErrorDetails {
            message: self.message.clone(),
            stack: self.stack.clone(),
        }
    }
}

/// Structured sandbox failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SandboxError {
    #[error("JavaScript sandbox unavailable for {operation}: {message}")]
    Unavailable {
        operation: &'static str,
        message: String,
    },
    #[error("{message}")]
    JavaScript {
        message: String,
        stack: Option<String>,
    },
    #[error("JavaScript sandbox transport error: {0}")]
    Transport(String),
}

impl SandboxError {
    pub fn js(error: JavaScriptError) -> Self {
        Self::JavaScript {
            message: error.message,
            stack: error.stack,
        }
    }

    pub fn details(&self) -> CordisErrorDetails {
        match self {
            Self::Unavailable { message, .. } | Self::Transport(message) => {
                CordisErrorDetails::message(message.clone())
            }
            Self::JavaScript { message, stack } => CordisErrorDetails {
                message: message.clone(),
                stack: stack.clone(),
            },
        }
    }
}

const TIMER_REDIRECT: &str = "Node timers are unavailable. Use the cordis timer service instead: declare inject: ['timer'] on your plugin and call ctx.timeout / ctx.interval after querying Host Service.listService for the exact overloads. Those calls are fiber effects, cleaned up automatically when stopped.";

/// Callable Node APIs disabled by the sandbox, paired with their Cordis redirect.
pub fn node_api_redirects() -> BTreeMap<&'static str, &'static str> {
    BTreeMap::from([
        (
            "require",
            "Node modules are unavailable. Use the cordis services on ctx instead — e.g. inject: ['fs'] for files, ['web'] for HTTP, ['bash'] for processes; query Service.listService with cordis_inspect first.",
        ),
        ("setTimeout", TIMER_REDIRECT),
        ("setInterval", TIMER_REDIRECT),
        ("setImmediate", TIMER_REDIRECT),
        ("clearTimeout", TIMER_REDIRECT),
        ("clearInterval", TIMER_REDIRECT),
        (
            "fetch",
            "Network access goes through the cordis web service: declare inject: ['web'] and call ctx.web (query Host Service.listService with cordis_inspect for its methods).",
        ),
    ])
}

/// Realm-safe extraction of the source-line/caret prelude a vm `SyntaxError` carries.
pub fn syntax_error_context(error: &JavaScriptError) -> String {
    let stack = error.stack.clone().unwrap_or_default();
    let lines: Vec<&str> = stack.split('\n').collect();
    let Some(message_index) = lines
        .iter()
        .position(|line| line.starts_with("SyntaxError"))
    else {
        return format!("{}: {}", error.name, error.message);
    };
    lines[..=message_index].join("\n")
}

/// Teaching text one parse failure produces, shared by define-time precheck and evaluation.
pub fn parse_error_message(half: SandboxHalf, context: &str) -> String {
    let offending_line = context.split('\n').nth(1).unwrap_or("");
    let prefix = format!(
        "dynamic package `{}` failed to parse:\n{context}\n",
        half.argument_name()
    );
    let typescript_cast = regex::Regex::new(r"\bas\b")
        .expect("static TypeScript-cast regex")
        .is_match(offending_line);
    if typescript_cast {
        return prefix
            + "The sandbox runs plain JavaScript, not TypeScript. Remove type annotations:\n"
            + "  ✗ { type: 'text' as const, text: x }\n"
            + "  ✓ { type: 'text', text: x }";
    }
    prefix
        + "Note: it runs as the BODY of an async function (line numbers are offset by the 1-line wrapper). "
        + "Check bracket balance — ending the returned plugin object with `});` closes a call that was never opened; "
        + "a plain `return { … }` ends with `}` (an optional `;`), never `)`."
}

const PRECHECK_SCRIPT: &str = r##"
import vm from 'node:vm'
function syntaxErrorContext(error) {
  const lines = String(error?.stack ?? '').split('\n')
  const messageIndex = lines.findIndex((line) => line.startsWith('SyntaxError'))
  if (messageIndex === -1) return String(error)
  return lines.slice(0, messageIndex + 1).join('\n')
}
let input = ''
process.stdin.setEncoding('utf8')
process.stdin.on('data', (chunk) => { input += chunk })
process.stdin.on('end', () => {
  const request = JSON.parse(input)
  const wrapped = `(async () => {\n${request.code}\n})()`
  try {
    // Constructing the function is compile-only; the body is never invoked.
    new Function(wrapped)
    process.stdout.write(JSON.stringify({ ok: true }) + '\n')
    return
  } catch (error) {
    if (!(typeof error === 'object' && error !== null && error.name === 'SyntaxError')) throw error
    let context = String(error)
    try {
      new vm.Script(wrapped, { filename: `cordis-dyn-${request.half}.js` })
    } catch (vmError) {
      if (typeof vmError === 'object' && vmError !== null && vmError.name === 'SyntaxError') {
        context = syntaxErrorContext(vmError)
      }
    }
    process.stdout.write(JSON.stringify({ ok: false, context }) + '\n')
  }
})
"##;

#[derive(Debug, Deserialize)]
struct PrecheckResponse {
    ok: bool,
    #[serde(default)]
    context: String,
}

/// Parse one half without running it. Like the TypeScript oracle this is synchronous and
/// keeps unparseable source out of the immutable package registry.
pub fn precheck_code(code: &str, half: SandboxHalf) -> Result<(), SandboxError> {
    let mut child = StdCommand::new("node")
        .args(["--input-type=module", "-e", PRECHECK_SCRIPT])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| SandboxError::Unavailable {
            operation: "parse validation",
            message: format!("failed to launch Node.js: {error}"),
        })?;
    let request = serde_json::to_vec(&json!({
        "code": code,
        "half": half.argument_name(),
    }))
    .map_err(|error| SandboxError::Transport(error.to_string()))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| SandboxError::Transport("Node.js stdin pipe unavailable".into()))?;
    stdin.write_all(&request).map_err(|error| {
        SandboxError::Transport(format!("failed to write parse request: {error}"))
    })?;
    drop(stdin);
    let output = child.wait_with_output().map_err(|error| {
        SandboxError::Transport(format!("failed to read parse result: {error}"))
    })?;
    let response: PrecheckResponse = serde_json::from_slice(&output.stdout).map_err(|error| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        SandboxError::Transport(format!(
            "invalid parse response ({error}); stderr: {}",
            stderr.trim()
        ))
    })?;
    if response.ok {
        Ok(())
    } else {
        Err(SandboxError::JavaScript {
            message: parse_error_message(half, &response.context),
            stack: None,
        })
    }
}

/// Events emitted by the JavaScript activation after evaluation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum SandboxEvent {
    Log {
        level: String,
        args: Vec<Value>,
    },
    HandleRegistered {
        method: String,
    },
    HandleRemoved {
        method: String,
    },
    ServiceProvided {
        name: String,
    },
    ServiceRemoved {
        name: String,
    },
    ListenerRegistered {
        #[serde(rename = "eventName")]
        event: String,
    },
    ListenerRemoved {
        #[serde(rename = "eventName")]
        event: String,
    },
    ToolRegistered {
        name: String,
    },
    ToolRemoved {
        name: String,
    },
}

/// Static metadata returned after the sandboxed plugin body and `apply` complete.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxActivationMetadata {
    pub plugin_name: String,
    #[serde(default)]
    pub inject: Vec<String>,
    #[serde(default)]
    pub effect_count: usize,
}

#[derive(Debug, Deserialize)]
struct WorkerResponse {
    id: u64,
    ok: bool,
    #[serde(default)]
    result: Value,
    #[serde(default)]
    error: Option<JavaScriptError>,
}

#[derive(Debug)]
enum WorkerLine {
    Response(WorkerResponse),
    Event(SandboxEvent),
}

type PendingMap = Arc<Mutex<HashMap<u64, oneshot::Sender<WorkerResponse>>>>;

/// One live Node/vm activation. There is one compatibility process per activation, so
/// disposing a run cannot retain sandbox timers, listeners, globals, or realm state.
pub struct NodeSandboxActivation {
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
    pending: PendingMap,
    next_request: AtomicU64,
    methods: Arc<RwLock<BTreeSet<String>>>,
    provided_services: Arc<RwLock<BTreeSet<String>>>,
    events: broadcast::Sender<SandboxEvent>,
    pub metadata: SandboxActivationMetadata,
}

impl std::fmt::Debug for NodeSandboxActivation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeSandboxActivation")
            .field("metadata", &self.metadata)
            .field("methods", &self.methods())
            .field("provided_services", &self.provided_services())
            .finish_non_exhaustive()
    }
}

impl NodeSandboxActivation {
    /// Create a fresh vm realm, evaluate `code` as an async-function body, and apply the
    /// plugin it returns. `available_services` are the names the host composition can satisfy;
    /// actual native service invocation remains behind the integration facade documented by
    /// the runner unit.
    pub async fn evaluate(
        code: &str,
        id: &str,
        vm_timeout_ms: u64,
        available_services: Vec<String>,
    ) -> Result<Arc<Self>, SandboxError> {
        let mut command = Command::new("node");
        command
            .args(["--input-type=module", "-e", SANDBOX_WORKER_SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = command.spawn().map_err(|error| SandboxError::Unavailable {
            operation: "dynamic host evaluation",
            message: format!("failed to launch Node.js: {error}"),
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| SandboxError::Transport("Node.js stdin pipe unavailable".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| SandboxError::Transport("Node.js stdout pipe unavailable".into()))?;
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let methods = Arc::new(RwLock::new(BTreeSet::new()));
        let provided_services = Arc::new(RwLock::new(BTreeSet::new()));
        let (events, _) = broadcast::channel(256);
        spawn_reader(
            stdout,
            pending.clone(),
            methods.clone(),
            provided_services.clone(),
            events.clone(),
        );
        let mut activation = Self {
            child: Mutex::new(child),
            stdin: Mutex::new(stdin),
            pending,
            next_request: AtomicU64::new(1),
            methods,
            provided_services,
            events,
            metadata: SandboxActivationMetadata {
                plugin_name: String::new(),
                inject: Vec::new(),
                effect_count: 0,
            },
        };
        let result = activation
            .call(
                "evaluate",
                json!({
                    "code": code,
                    "id": id,
                    "timeout": vm_timeout_ms,
                    "availableServices": available_services,
                }),
            )
            .await?;
        let metadata: SandboxActivationMetadata =
            serde_json::from_value(result).map_err(|error| {
                SandboxError::Transport(format!("malformed activation metadata: {error}"))
            })?;
        activation.metadata = metadata;
        Ok(Arc::new(activation))
    }

    /// Subscribe to asynchronous sandbox events. Events that occurred before subscription are
    /// not replayed, matching a live host event listener rather than a durable log.
    pub fn subscribe(&self) -> broadcast::Receiver<SandboxEvent> {
        self.events.subscribe()
    }

    pub fn methods(&self) -> Vec<String> {
        self.methods
            .read()
            .expect("sandbox methods poisoned")
            .iter()
            .cloned()
            .collect()
    }

    pub fn has_method(&self, method: &str) -> bool {
        self.methods
            .read()
            .expect("sandbox methods poisoned")
            .contains(method)
    }

    pub fn provided_services(&self) -> Vec<String> {
        self.provided_services
            .read()
            .expect("sandbox services poisoned")
            .iter()
            .cloned()
            .collect()
    }

    /// Invoke one exact registered Host method and return its lossless JSON value.
    pub async fn invoke(&self, method: &str, args: Value) -> Result<Value, SandboxError> {
        let value = self
            .call("invoke", json!({ "method": method, "args": args }))
            .await?;
        Ok(value)
    }

    /// Emit one Host event into listeners the activation registered through `ctx.on`.
    pub async fn emit_event(&self, event: &str, payload: Value) -> Result<(), SandboxError> {
        self.call("emit", json!({ "event": event, "payload": payload }))
            .await?;
        Ok(())
    }

    /// Run JavaScript effects and terminate the compatibility process.
    pub async fn dispose(&self) {
        let _ = self.call("dispose", json!({})).await;
        let _ = self.child.lock().await.kill().await;
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, SandboxError> {
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let mut line = serde_json::to_string(&json!({
            "id": id,
            "method": method,
            "params": params,
        }))
        .map_err(|error| SandboxError::Transport(error.to_string()))?;
        line.push('\n');
        let write = {
            let mut stdin = self.stdin.lock().await;
            match stdin.write_all(line.as_bytes()).await {
                Ok(()) => stdin.flush().await,
                Err(error) => Err(error),
            }
        };
        if let Err(error) = write {
            self.pending.lock().await.remove(&id);
            return Err(SandboxError::Transport(format!(
                "Node.js sandbox write failed: {error}"
            )));
        }
        let response = rx.await.map_err(|_| {
            SandboxError::Transport("Node.js sandbox exited before answering".into())
        })?;
        debug_assert_eq!(response.id, id);
        if response.ok {
            Ok(response.result)
        } else {
            let error = response.error.unwrap_or_else(|| JavaScriptError {
                name: "Error".into(),
                message: "unknown JavaScript sandbox failure".into(),
                stack: None,
            });
            Err(SandboxError::js(error))
        }
    }
}

fn spawn_reader(
    stdout: dsh_prelude::tokio::process::ChildStdout,
    pending: PendingMap,
    methods: Arc<RwLock<BTreeSet<String>>>,
    provided_services: Arc<RwLock<BTreeSet<String>>>,
    events: broadcast::Sender<SandboxEvent>,
) {
    dsh_prelude::tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if line.trim().is_empty() {
                continue;
            }
            let parsed = serde_json::from_str::<Value>(&line);
            let Ok(value) = parsed else {
                continue;
            };
            let line = if value.get("kind").and_then(Value::as_str) == Some("response") {
                serde_json::from_value::<WorkerResponse>(value)
                    .ok()
                    .map(WorkerLine::Response)
            } else {
                serde_json::from_value::<SandboxEvent>(value)
                    .ok()
                    .map(WorkerLine::Event)
            };
            match line {
                Some(WorkerLine::Response(response)) => {
                    if let Some(sender) = pending.lock().await.remove(&response.id) {
                        let _ = sender.send(response);
                    }
                }
                Some(WorkerLine::Event(event)) => {
                    match &event {
                        SandboxEvent::HandleRegistered { method } => {
                            methods
                                .write()
                                .expect("sandbox methods poisoned")
                                .insert(method.clone());
                        }
                        SandboxEvent::HandleRemoved { method } => {
                            methods
                                .write()
                                .expect("sandbox methods poisoned")
                                .remove(method);
                        }
                        SandboxEvent::ServiceProvided { name } => {
                            provided_services
                                .write()
                                .expect("sandbox services poisoned")
                                .insert(name.clone());
                        }
                        SandboxEvent::ServiceRemoved { name } => {
                            provided_services
                                .write()
                                .expect("sandbox services poisoned")
                                .remove(name);
                        }
                        SandboxEvent::Log { level, args } => {
                            let rendered = render_log_args(args);
                            if level == "error" {
                                eprintln!("{rendered}");
                            } else {
                                println!("{rendered}");
                            }
                        }
                        _ => {}
                    }
                    let _ = events.send(event);
                }
                None => {}
            }
        }
        let mut pending = pending.lock().await;
        for (id, sender) in pending.drain() {
            let _ = sender.send(WorkerResponse {
                id,
                ok: false,
                result: Value::Null,
                error: Some(JavaScriptError::plain(
                    "Node.js sandbox exited before answering",
                )),
            });
        }
    });
}

fn render_log_args(args: &[Value]) -> String {
    args.iter()
        .map(|value| {
            if let Some(text) = value.as_str() {
                text.to_owned()
            } else {
                serde_json::to_string(value).unwrap_or_else(|_| String::from("<unprintable>"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const SANDBOX_WORKER_SCRIPT: &str = r##"
import vm from 'node:vm'
import readline from 'node:readline'

const TIMER_REDIRECT = 'Node timers are unavailable. Use the cordis timer service instead: declare inject: [\'timer\'] on your plugin and call ctx.timeout / ctx.interval after querying Host Service.listService for the exact overloads. Those calls are fiber effects, cleaned up automatically when stopped.'
const NODE_API_REDIRECTS = {
  require: 'Node modules are unavailable. Use the cordis services on ctx instead — e.g. inject: [\'fs\'] for files, [\'web\'] for HTTP, [\'bash\'] for processes; query Service.listService with cordis_inspect first.',
  setTimeout: TIMER_REDIRECT,
  setInterval: TIMER_REDIRECT,
  setImmediate: TIMER_REDIRECT,
  clearTimeout: TIMER_REDIRECT,
  clearInterval: TIMER_REDIRECT,
  fetch: 'Network access goes through the cordis web service: declare inject: [\'web\'] and call ctx.web (query Host Service.listService with cordis_inspect for its methods).',
}
const CTX_VERBS = new Set(['effect', 'on', 'once', 'provide', 'timeout', 'interval', 'setTimeout', 'setInterval', 'throttle', 'debounce'])
const TIMER_VERBS = new Set(['timeout', 'interval', 'setTimeout', 'setInterval', 'throttle', 'debounce'])
const FRAMEWORK_KEYS = new Set(['root', 'parent', 'scope', 'fiber', 'reflect', 'registry', 'events', 'extend', 'isolate', 'intercept', 'plugin', 'set', 'mixin'])

function write(value) {
  process.stdout.write(JSON.stringify(value) + '\n')
}
function notify(event) {
  write({ kind: 'event', ...event })
}
function errorDetails(error) {
  if (typeof error !== 'object' || error === null) return { name: 'Error', message: String(error) }
  return {
    name: typeof error.name === 'string' ? error.name : 'Error',
    message: typeof error.message === 'string' ? error.message : Object.prototype.toString.call(error),
    ...(typeof error.stack === 'string' ? { stack: error.stack } : {}),
  }
}
function jsonClone(value, path = 'value') {
  if (value === null || typeof value === 'string' || typeof value === 'boolean') return value
  if (typeof value === 'number') {
    if (!Number.isFinite(value) || Object.is(value, -0)) throw new Error(`${path} must be lossless JSON data`)
    return value
  }
  if (Array.isArray(value)) return value.map((entry, index) => jsonClone(entry, `${path}[${index}]`))
  if (typeof value === 'object') {
    const prototype = Object.getPrototypeOf(value)
    if (prototype !== null && prototype !== Object.prototype) throw new Error(`${path} must be lossless JSON data`)
    const output = {}
    for (const [key, entry] of Object.entries(value)) output[key] = jsonClone(entry, `${path}.${key}`)
    return output
  }
  throw new Error(`${path} must be lossless JSON data`)
}
function taggedConsole(id) {
  const tag = `[cordis:${id}]`
  const send = (level) => (...args) => notify({
    event: 'log', level, args: [tag, ...args.map((arg) => {
      if (arg === undefined) return null
      try { return jsonClone(arg, 'console argument') } catch { return String(arg) }
    })],
  })
  const log = send('log')
  return { log, info: log, warn: log, debug: log, error: send('error') }
}
function nodeApiTraps() {
  const traps = {}
  for (const [name, redirect] of Object.entries(NODE_API_REDIRECTS)) {
    traps[name] = () => { throw new Error(`${name} is not available in the dynamic package sandbox — ${redirect}`) }
  }
  return traps
}
const DUAL_REALM_INSTANCEOF_PRELUDE = `
(hostIntrinsics) => {
  'use strict'
  const ordinary = Function.prototype[Symbol.hasInstance]
  for (const name of Object.keys(hostIntrinsics)) {
    const VmCtor = globalThis[name]
    const HostCtor = hostIntrinsics[name]
    if (typeof VmCtor !== 'function' || typeof HostCtor !== 'function') continue
    Object.defineProperty(VmCtor, Symbol.hasInstance, {
      value: (instance) => ordinary.call(VmCtor, instance) || ordinary.call(HostCtor, instance),
      configurable: true,
    })
  }
}
`
function patchDualRealmInstanceof(sandbox) {
  const patch = vm.runInContext(DUAL_REALM_INSTANCEOF_PRELUDE, sandbox)
  patch({ Object, Array, Function, Error, TypeError, RangeError, SyntaxError, Promise, RegExp, Date, Map, Set })
}
function isPlugin(value) {
  if (typeof value === 'function') return true
  return typeof value === 'object' && value !== null && typeof value.apply === 'function'
}
function extractInject(plugin) {
  const raw = plugin?.inject
  if (Array.isArray(raw)) return raw.filter((entry) => typeof entry === 'string')
  if (raw && typeof raw === 'object') return Object.keys(raw)
  return []
}
function pluginName(plugin) {
  return typeof plugin?.name === 'string' && plugin.name.length > 0 ? plugin.name : '<anonymous>'
}

const activation = {
  active: false,
  handlers: new Map(),
  listeners: new Map(),
  tools: new Map(),
  disposers: [],
  timers: new Set(),
  services: Object.create(null),
  availableServices: new Set(),
  declared: new Set(),
}

function cleanupRegistration(collection, key, eventName) {
  return () => {
    if (!collection.has(key)) return
    collection.delete(key)
    notify({ event: eventName, ...(eventName === 'handleRemoved' ? { method: key } : eventName === 'serviceRemoved' ? { name: key } : eventName === 'listenerRemoved' ? { eventName: key } : { name: key }) })
  }
}
function registerEffectCleanup(cleanup) {
  if (typeof cleanup === 'function') activation.disposers.push(cleanup)
}
function registerTimer(timer) {
  activation.timers.add(timer)
  return () => {
    activation.timers.delete(timer)
    if (timer?.refresh) clearInterval(timer)
    else clearTimeout(timer)
  }
}
function makeToolsFacade() {
  return {
    register(tool) {
      if (!tool || typeof tool !== 'object' || typeof tool.name !== 'string' || tool.name.length === 0) {
        throw new Error('harness.registerTool needs a dynamic tool definition produced by harness.defineTool')
      }
      activation.tools.set(tool.name, tool)
      notify({ event: 'toolRegistered', name: tool.name })
      return cleanupRegistration(activation.tools, tool.name, 'toolRemoved')
    },
    schemas() {
      return [...activation.tools.values()].map((tool) => ({
        name: tool.name,
        description: tool.description,
        parameters: jsonClone(tool.parameters ?? {}, 'tool parameters'),
      }))
    },
    get(name) {
      const tool = activation.tools.get(name)
      return tool === undefined ? undefined : { name: tool.name, description: tool.description, parameters: jsonClone(tool.parameters ?? {}, 'tool parameters') }
    },
  }
}
function makeContext() {
  const tools = makeToolsFacade()
  const denyRead = (prop) => {
    if (activation.services[prop] !== undefined || activation.availableServices.has(prop)) {
      throw new Error(`service "${prop}" is not injected. Declare it: inject: ['${prop}', …] on your plugin, so cordis parks this dynamic package if the provider later goes away.`)
    }
    throw new Error(`sandbox ctx does not expose "${prop}". Available: ctx.tools.register / ctx.on / ctx.provide / the timer helpers after injecting timer, and any service you declared in inject. Framework internals (root, fiber, registry, extend, plugin, …) are withheld by design.`)
  }
  const readService = (name, requireDeclaration) => {
    if (name === 'tools') return tools
    if (requireDeclaration && !activation.declared.has(name)) denyRead(name)
    return activation.services[name]
  }
  const get = (name) => readService(name, false)
  return new Proxy({}, {
    get(_target, prop) {
      if (prop === 'tools') return tools
      if (prop === 'get') return get
      if (typeof prop !== 'string') return undefined
      if (CTX_VERBS.has(prop)) {
        return (...args) => {
          if (TIMER_VERBS.has(prop) && !activation.declared.has('timer')) denyRead('timer')
          if (prop === 'on' || prop === 'once') {
            const [event, listener] = args
            if (typeof event !== 'string' || typeof listener !== 'function') throw new Error(`ctx.${prop} needs an event name and listener`)
            const key = `${event}:${activation.listeners.size}`
            activation.listeners.set(key, { event, listener, once: prop === 'once' })
            notify({ event: 'listenerRegistered', eventName: event })
            return () => {
              if (activation.listeners.delete(key)) notify({ event: 'listenerRemoved', eventName: event })
            }
          }
          if (prop === 'provide') {
            const [name, value] = args
            if (typeof name !== 'string' || name.length === 0) throw new Error('ctx.provide needs a non-empty service name')
            activation.services[name] = value
            notify({ event: 'serviceProvided', name })
            const dispose = () => {
              if (activation.services[name] === value) {
                delete activation.services[name]
                notify({ event: 'serviceRemoved', name })
              }
            }
            activation.disposers.push(dispose)
            return dispose
          }
          if (prop === 'effect') {
            const cleanup = args[0]?.()
            registerEffectCleanup(cleanup)
            return cleanup
          }
          const [callback, delay, ...rest] = args
          const interval = prop === 'interval' || prop === 'setInterval'
          const timer = interval
            ? setInterval(callback, delay, ...rest)
            : setTimeout(callback, delay, ...rest)
          registerTimer(timer)
          return timer
        }
      }
      if (FRAMEWORK_KEYS.has(prop)) denyRead(prop)
      return readService(prop, true)
    },
    set(_target, prop) {
      throw new Error(`sandbox ctx is read-only; cannot assign "${String(prop)}"`)
    },
    has(_target, prop) {
      return prop === 'tools' || prop === 'get'
        || (typeof prop === 'string' && ((CTX_VERBS.has(prop) && (!TIMER_VERBS.has(prop) || activation.declared.has('timer'))) || activation.declared.has(prop)))
    },
  })
}

function normalizeHandler(method, fn) {
  if (typeof method !== 'string' || method.length === 0) throw new Error('harness.handle(method, fn) needs a non-empty string method name')
  if (typeof fn !== 'function') throw new Error(`harness.handle("${method}") needs a handler function as its second argument`)
  return { method, handler: fn }
}
function sandboxDefineTool(definition) {
  if (!definition || typeof definition !== 'object' || Array.isArray(definition)) throw new Error('harness.defineTool options must be an object')
  if (typeof definition.execute !== 'function') throw new Error('harness.defineTool execute must be a function')
  if (!definition.output || typeof definition.output !== 'object') throw new Error('harness.defineTool output must declare { schema, render, presentationMeta? }')
  if (typeof definition.output.render !== 'function') throw new Error('harness.defineTool output.render must be a function')
  if (definition.output.presentationMeta !== undefined && typeof definition.output.presentationMeta !== 'function') {
    throw new Error('harness.defineTool output.presentationMeta must be a function')
  }
  return definition
}
function makeHarness() {
  return {
    defineTool: sandboxDefineTool,
    registerTool(ctx, tool) {
      if (!ctx || typeof ctx !== 'object' || !ctx.tools || typeof ctx.tools.register !== 'function') {
        throw new Error('harness.registerTool needs the sandbox plugin ctx')
      }
      return ctx.tools.register(tool)
    },
    handle(method, fn) {
      const normalized = normalizeHandler(method, fn)
      activation.handlers.set(normalized.method, normalized.handler)
      notify({ event: 'handleRegistered', method: normalized.method })
      return cleanupRegistration(activation.handlers, normalized.method, 'handleRemoved')
    },
  }
}

async function evaluate(params) {
  const id = params.id
  const sandbox = {
    ...nodeApiTraps(),
    console: taggedConsole(id),
    harness: makeHarness(),
    btoa: (s) => Buffer.from(s, 'utf-8').toString('base64'),
    atob: (s) => Buffer.from(s, 'base64').toString('utf-8'),
    TextEncoder,
    TextDecoder,
  }
  vm.createContext(sandbox)
  patchDualRealmInstanceof(sandbox)
  let plugin
  try {
    plugin = await vm.runInContext(`(async () => {\n${params.code}\n})()`, sandbox, {
      filename: `cordis-dyn-${id}.js`,
      timeout: Number(params.timeout),
    })
  } catch (error) {
    if (typeof error === 'object' && error !== null && error.name === 'SyntaxError') {
      const lines = String(error.stack ?? '').split('\n')
      const index = lines.findIndex((line) => line.startsWith('SyntaxError'))
      const context = index === -1 ? String(error) : lines.slice(0, index + 1).join('\n')
      const offendingLine = context.split('\n')[1] ?? ''
      const hint = /\bas\b/.test(offendingLine)
        ? "The sandbox runs plain JavaScript, not TypeScript. Remove type annotations:\n  ✗ { type: 'text' as const, text: x }\n  ✓ { type: 'text', text: x }"
        : 'Note: it runs as the BODY of an async function (line numbers are offset by the 1-line wrapper). Check bracket balance — ending the returned plugin object with `});` closes a call that was never opened; a plain `return { … }` ends with `}` (an optional `;`), never `)`.'
      throw new Error(`dynamic package \`code.host\` failed to parse:\n${context}\n${hint}`)
    }
    throw error
  }
  if (!isPlugin(plugin)) {
    throw new Error(plugin === undefined
      ? 'the Host half returned `undefined` — did you forget `return`?'
      : 'the Host half must return a Plugin function or an object with apply(ctx)')
  }
  activation.availableServices = new Set(params.availableServices ?? [])
  activation.declared = new Set(extractInject(plugin))
  for (const name of activation.declared) {
    if (!(name in activation.services) && activation.availableServices.has(name)) activation.services[name] = {}
  }
  const missing = [...activation.declared].filter((name) => !activation.availableServices.has(name))
  if (missing.length === 0) {
    const ctx = makeContext()
    if (typeof plugin === 'function') await plugin(ctx)
    else await plugin.apply(ctx)
  }
  activation.active = true
  return {
    pluginName: pluginName(plugin),
    inject: [...activation.declared],
    effectCount: activation.disposers.length,
  }
}

async function invoke(params) {
  const handler = activation.handlers.get(params.method)
  if (handler === undefined) throw new Error(`dynamic plugin registered no Host method "${params.method}"`)
  return jsonClone(await handler(params.args), `harness.handle("${params.method}") result`)
}

async function emit(params) {
  const deliveries = []
  for (const [key, entry] of [...activation.listeners]) {
    if (entry.event !== params.event) continue
    deliveries.push(Promise.resolve().then(() => entry.listener(params.payload)))
    if (entry.once) {
      activation.listeners.delete(key)
      notify({ event: 'listenerRemoved', eventName: entry.event })
    }
  }
  await Promise.all(deliveries)
  return null
}

async function dispose() {
  activation.active = false
  for (const timer of activation.timers) {
    if (timer?.refresh) clearInterval(timer)
    else clearTimeout(timer)
  }
  activation.timers.clear()
  const disposers = activation.disposers.splice(0).reverse()
  const errors = []
  for (const dispose of disposers) {
    try { await dispose() } catch (error) { errors.push(error?.message ?? String(error)) }
  }
  if (errors.length > 0) throw new Error(errors.join('; '))
  return null
}

const lines = readline.createInterface({ input: process.stdin, crlfDelay: Infinity })
lines.on('line', (line) => {
  void (async () => {
    let request
    try { request = JSON.parse(line) } catch (error) {
      write({ kind: 'response', id: 0, ok: false, error: errorDetails(error) })
      return
    }
    try {
      let result
      if (request.method === 'evaluate') result = await evaluate(request.params)
      else if (request.method === 'invoke') result = await invoke(request.params)
      else if (request.method === 'emit') result = await emit(request.params)
      else if (request.method === 'dispose') result = await dispose()
      else throw new Error(`unknown sandbox method: ${request.method}`)
      write({ kind: 'response', id: request.id, ok: true, result: result === undefined ? null : result })
    } catch (error) {
      write({ kind: 'response', id: request.id, ok: false, error: errorDetails(error) })
    }
  })()
})
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_context_keeps_the_vm_prelude() {
        let error = JavaScriptError {
            name: "SyntaxError".into(),
            message: "Unexpected token".into(),
            stack: Some("bad line\n  ^\nSyntaxError: Unexpected token\nrest".into()),
        };
        assert_eq!(
            syntax_error_context(&error),
            "bad line\n  ^\nSyntaxError: Unexpected token"
        );
    }

    #[test]
    fn parse_message_uses_the_typescript_lesson_only_on_the_offending_line() {
        let message = parse_error_message(
            SandboxHalf::Host,
            "wrapper\nreturn { type: 'x' as const }\n^\nSyntaxError: no",
        );
        assert!(message.contains("plain JavaScript, not TypeScript"));
        let ordinary =
            parse_error_message(SandboxHalf::Host, "wrapper\nreturn {\n^\nSyntaxError: no");
        assert!(ordinary.contains("BODY of an async function"));
    }

    #[test]
    fn redirects_name_cordis_alternatives() {
        let redirects = node_api_redirects();
        assert!(redirects["require"].contains("inject: ['fs']"));
        assert!(redirects["fetch"].contains("ctx.web"));
        assert!(redirects["setTimeout"].contains("ctx.timeout / ctx.interval"));
    }
}
