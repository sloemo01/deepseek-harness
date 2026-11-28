//! Isolated Node.js subprocess backend for [`JsBridge`].
//!
//! Spawns lazily only when a `!!js` expression or existing JavaScript plugin is
//! actually evaluated/mounted. All protocol framing uses dedicated NDJSON lines
//! over stdin/stdout with `console.*` redirected away from stdout.

use crate::js_bridge::{
    EvalScope, EvalValue, JsActivation, JsBridge, JsBridgeError, JsDisposeReport, JsLogLevel,
    JsLogRecord, JsPluginMetadata, JsPluginSpec,
};
use dsh_prelude::{
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::{self, Value, json},
    tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        process::{Child, ChildStdin, ChildStdout, Command},
        sync::Mutex,
        time::{self, Duration},
    },
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
};

const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Configuration for [`NodeJsBridge`].
#[derive(Debug, Clone)]
pub struct NodeJsBridgeConfig {
    /// Executable name or path for Node.js (defaults to `"node"`).
    pub node_bin: PathBuf,
    /// Per-RPC request timeout.
    pub request_timeout: Duration,
}

impl Default for NodeJsBridgeConfig {
    fn default() -> Self {
        Self {
            node_bin: PathBuf::from("node"),
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
        }
    }
}

struct WorkerProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

/// Replaceable [`JsBridge`] backend backed by an isolated Node.js ESM worker.
pub struct NodeJsBridge {
    config: NodeJsBridgeConfig,
    worker: Mutex<Option<WorkerProcess>>,
    next_id: AtomicU64,
}

impl Default for NodeJsBridge {
    fn default() -> Self {
        Self::new(NodeJsBridgeConfig::default())
    }
}

impl NodeJsBridge {
    pub fn new(config: NodeJsBridgeConfig) -> Self {
        Self {
            config,
            worker: Mutex::new(None),
            next_id: AtomicU64::new(1),
        }
    }

    fn spawn_worker(&self) -> Result<WorkerProcess, JsBridgeError> {
        let mut cmd = Command::new(&self.config.node_bin);
        cmd.args(["--input-type=module", "-e", WORKER_SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .map_err(|err| JsBridgeError::BridgeUnavailable {
                operation: "spawn_node_worker",
                reason: format!(
                    "failed to launch Node.js ({}): {err}",
                    self.config.node_bin.display()
                ),
            })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| JsBridgeError::RuntimeTransport {
                message: "node worker stdin pipe unavailable".to_owned(),
            })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| JsBridgeError::RuntimeTransport {
                message: "node worker stdout pipe unavailable".to_owned(),
            })?;

        Ok(WorkerProcess {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }

    async fn call_worker(
        &self,
        method: &str,
        params: Value,
    ) -> Result<WorkerResponse, JsBridgeError> {
        let mut guard = self.worker.lock().await;
        if guard.is_none() {
            *guard = Some(self.spawn_worker()?);
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let request = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        let mut line =
            serde_json::to_string(&request).map_err(|err| JsBridgeError::RuntimeTransport {
                message: format!("failed to serialize bridge request: {err}"),
            })?;
        line.push('\n');

        let worker = guard.as_mut().expect("worker just initialized");
        let io_result = time::timeout(self.config.request_timeout, async {
            worker.stdin.write_all(line.as_bytes()).await?;
            worker.stdin.flush().await?;
            let mut response_line = String::new();
            let read = worker.stdout.read_line(&mut response_line).await?;
            if read == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "node worker exited unexpectedly",
                ));
            }
            Ok(response_line)
        })
        .await;

        let response_line = match io_result {
            Ok(Ok(line)) => line,
            Ok(Err(err)) => {
                if let Some(mut dead) = guard.take() {
                    let _ = dead.child.kill().await;
                }
                return Err(JsBridgeError::RuntimeTransport {
                    message: format!("node worker I/O error during {method}: {err}"),
                });
            }
            Err(_) => {
                if let Some(mut timed_out) = guard.take() {
                    let _ = timed_out.child.kill().await;
                }
                return Err(JsBridgeError::RuntimeTransport {
                    message: format!(
                        "node worker timed out after {:?} during {method}",
                        self.config.request_timeout
                    ),
                });
            }
        };

        serde_json::from_str::<WorkerResponse>(&response_line).map_err(|err| {
            JsBridgeError::RuntimeTransport {
                message: format!("invalid response from node worker: {err}"),
            }
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkerResponse {
    ok: bool,
    #[serde(default)]
    result: Value,
    #[serde(default)]
    error: Option<WorkerError>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkerError {
    #[serde(default)]
    kind: String,
    message: String,
    #[serde(default)]
    stack: Option<String>,
    #[serde(default)]
    specifier: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WireScope<'a> {
    env: &'a BTreeMap<String, String>,
    cwd: Option<String>,
    dsh_home: Option<String>,
    services: &'a BTreeMap<String, Value>,
    service_names: &'a [String],
}

impl<'a> From<&'a EvalScope> for WireScope<'a> {
    fn from(scope: &'a EvalScope) -> Self {
        Self {
            env: &scope.env,
            cwd: scope.cwd.as_ref().map(|p| p.to_string_lossy().into_owned()),
            dsh_home: scope
                .dsh_home
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            services: &scope.services,
            service_names: &scope.service_names,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EvalWireResult {
    value: Value,
    #[serde(default)]
    is_undefined: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InspectWireResult {
    resolved_name: String,
    #[serde(default)]
    declared_inject: Vec<String>,
    has_default_export: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActivateWireResult {
    activation_id: String,
    resolved_name: String,
    #[serde(default)]
    declared_inject: Vec<String>,
    #[serde(default)]
    provided_services: BTreeMap<String, Value>,
    #[serde(default)]
    effect_count: usize,
    #[serde(default)]
    logs: Vec<WireLogRecord>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DisposeWireResult {
    #[serde(default)]
    disposed_effects: usize,
    #[serde(default)]
    errors: Vec<String>,
    #[serde(default)]
    logs: Vec<WireLogRecord>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireLogRecord {
    level: String,
    message: String,
}

fn convert_logs(logs: Vec<WireLogRecord>) -> Vec<JsLogRecord> {
    logs.into_iter()
        .map(|entry| JsLogRecord {
            level: match entry.level.as_str() {
                "debug" => JsLogLevel::Debug,
                "warn" => JsLogLevel::Warn,
                "error" => JsLogLevel::Error,
                _ => JsLogLevel::Info,
            },
            message: entry.message,
        })
        .collect()
}

#[async_trait]
impl JsBridge for NodeJsBridge {
    fn backend_name(&self) -> &'static str {
        "node-subprocess-v1"
    }

    async fn eval_expression(
        &self,
        expr: &str,
        scope: &EvalScope,
    ) -> Result<EvalValue, JsBridgeError> {
        let response = self
            .call_worker(
                "eval",
                json!({
                    "expr": expr,
                    "scope": WireScope::from(scope),
                }),
            )
            .await?;

        if !response.ok {
            let err = response.error.unwrap_or(WorkerError {
                kind: "eval".to_owned(),
                message: "unknown evaluation failure".to_owned(),
                stack: None,
                specifier: None,
            });
            return Err(JsBridgeError::ExpressionEval {
                expr: expr.to_owned(),
                message: err.message,
                stack: err.stack,
                location: None,
            });
        }

        let parsed: EvalWireResult = serde_json::from_value(response.result).map_err(|err| {
            JsBridgeError::RuntimeTransport {
                message: format!("malformed eval response: {err}"),
            }
        })?;

        Ok(if parsed.is_undefined {
            EvalValue::Undefined
        } else {
            EvalValue::Value(parsed.value)
        })
    }

    async fn inspect_plugin(
        &self,
        specifier: &str,
        base_url: Option<&str>,
    ) -> Result<JsPluginMetadata, JsBridgeError> {
        let response = self
            .call_worker(
                "inspect",
                json!({
                    "specifier": specifier,
                    "baseUrl": base_url,
                }),
            )
            .await?;

        if !response.ok {
            return Err(map_import_error(specifier, response.error));
        }

        let parsed: InspectWireResult = serde_json::from_value(response.result).map_err(|err| {
            JsBridgeError::RuntimeTransport {
                message: format!("malformed inspect response: {err}"),
            }
        })?;

        Ok(JsPluginMetadata {
            specifier: specifier.to_owned(),
            resolved_name: parsed.resolved_name,
            declared_inject: parsed.declared_inject,
            has_default_export: parsed.has_default_export,
        })
    }

    async fn activate_plugin(
        &self,
        spec: &JsPluginSpec,
        scope: &EvalScope,
    ) -> Result<JsActivation, JsBridgeError> {
        let activation_id = format!("js-act-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let response = self
            .call_worker(
                "activate",
                json!({
                    "activationId": activation_id,
                    "id": spec.id,
                    "specifier": spec.specifier,
                    "baseUrl": spec.base_url,
                    "config": spec.config,
                    "scope": WireScope::from(scope),
                }),
            )
            .await?;

        if !response.ok {
            let err = response.error.unwrap_or(WorkerError {
                kind: "apply".to_owned(),
                message: "unknown plugin activation failure".to_owned(),
                stack: None,
                specifier: Some(spec.specifier.clone()),
            });
            return match err.kind.as_str() {
                "module_not_found" => Err(JsBridgeError::ModuleNotFound {
                    specifier: err.specifier.unwrap_or_else(|| spec.specifier.clone()),
                    message: err.message,
                    location: None,
                }),
                "import" => Err(JsBridgeError::PluginImport {
                    specifier: err.specifier.unwrap_or_else(|| spec.specifier.clone()),
                    message: err.message,
                    stack: err.stack,
                }),
                _ => Err(JsBridgeError::PluginApply {
                    plugin_id: spec.id.clone(),
                    specifier: spec.specifier.clone(),
                    message: err.message,
                    stack: err.stack,
                }),
            };
        }

        let parsed: ActivateWireResult =
            serde_json::from_value(response.result).map_err(|err| {
                JsBridgeError::RuntimeTransport {
                    message: format!("malformed activate response: {err}"),
                }
            })?;

        Ok(JsActivation {
            activation_id: parsed.activation_id,
            resolved_name: parsed.resolved_name,
            declared_inject: parsed.declared_inject,
            provided_services: parsed.provided_services,
            effect_count: parsed.effect_count,
            logs: convert_logs(parsed.logs),
        })
    }

    async fn dispose_plugin(&self, activation_id: &str) -> Result<JsDisposeReport, JsBridgeError> {
        // If no worker is running, nothing is left to dispose.
        if self.worker.lock().await.is_none() {
            return Ok(JsDisposeReport::default());
        }

        let response = self
            .call_worker(
                "dispose",
                json!({
                    "activationId": activation_id,
                }),
            )
            .await?;

        if !response.ok {
            let message = response
                .error
                .map(|err| err.message)
                .unwrap_or_else(|| "unknown dispose failure".to_owned());
            return Err(JsBridgeError::PluginDispose {
                plugin_id: activation_id.to_owned(),
                message,
            });
        }

        let parsed: DisposeWireResult = serde_json::from_value(response.result).map_err(|err| {
            JsBridgeError::RuntimeTransport {
                message: format!("malformed dispose response: {err}"),
            }
        })?;

        Ok(JsDisposeReport {
            disposed_effects: parsed.disposed_effects,
            errors: parsed.errors,
            logs: convert_logs(parsed.logs),
        })
    }

    async fn shutdown(&self) -> Result<(), JsBridgeError> {
        let has_worker = self.worker.lock().await.is_some();
        if !has_worker {
            return Ok(());
        }
        let _ = self.call_worker("shutdown", json!({})).await;
        if let Some(mut worker) = self.worker.lock().await.take() {
            let _ = time::timeout(Duration::from_secs(5), worker.child.wait()).await;
            let _ = worker.child.kill().await;
        }
        Ok(())
    }
}

fn map_import_error(specifier: &str, error: Option<WorkerError>) -> JsBridgeError {
    let err = error.unwrap_or(WorkerError {
        kind: "import".to_owned(),
        message: "unknown import failure".to_owned(),
        stack: None,
        specifier: Some(specifier.to_owned()),
    });
    if err.kind == "module_not_found" {
        JsBridgeError::ModuleNotFound {
            specifier: err.specifier.unwrap_or_else(|| specifier.to_owned()),
            message: err.message,
            location: None,
        }
    } else {
        JsBridgeError::PluginImport {
            specifier: err.specifier.unwrap_or_else(|| specifier.to_owned()),
            message: err.message,
            stack: err.stack,
        }
    }
}

/// Embedded ESM worker script executed by `NodeJsBridge`.
///
/// Mirrors:
/// - `vendor/loader/src/config/utils.ts` (`evaluate`)
/// - `vendor/loader/src/index.ts` (`unwrapExports`)
/// - `vendor/loader/src/config/tree.ts` (`ModuleNotFoundError` classification)
/// - `packages/util/home-paths/src/index.ts` (`dshHomePath`, `dshPath`)
/// - `vendor/cordis/src/fiber.ts` (LIFO `ctx.effect` disposal & rollback)
const WORKER_SCRIPT: &str = r#"
import { createInterface } from 'node:readline';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const writeRaw = process.stdout.write.bind(process.stdout);
const writeErr = (...args) => {
  try {
    process.stderr.write(args.map((a) => (typeof a === 'string' ? a : JSON.stringify(a))).join(' ') + '\n');
  } catch {
    // ignore stderr failures
  }
};
console.log = writeErr;
console.info = writeErr;
console.warn = writeErr;
console.error = writeErr;
console.debug = writeErr;

function expandTilde(input) {
  if (input === '~') return os.homedir();
  if (input.startsWith('~/') || input.startsWith('~\\')) {
    return path.join(os.homedir(), input.slice(2));
  }
  return input;
}

function resolveDshHome(configured, env) {
  const raw = typeof configured === 'string' && configured.trim() !== ''
    ? configured
    : (typeof env.DSH_HOME === 'string' && env.DSH_HOME.trim() !== '' ? env.DSH_HOME : undefined);
  if (raw !== undefined) {
    return path.resolve(expandTilde(raw.trim()));
  }
  return path.resolve(path.join(os.homedir(), '.dsh'));
}

function makePathHelpers(scope, effectiveEnv) {
  const defaultHome = scope?.dshHome ?? undefined;
  const dshHomePath = (...segments) => path.join(resolveDshHome(defaultHome, effectiveEnv), ...segments);
  const dshPath = (location, ...segments) => {
    if (typeof location === 'string') {
      return path.join(resolveDshHome(defaultHome, effectiveEnv), location, ...segments);
    }
    return path.join(resolveDshHome(location?.dshHome ?? defaultHome, effectiveEnv), location.category, ...segments);
  };
  return { dshHomePath, dshPath };
}

function makeScopedProcess(scope, effectiveEnv) {
  const cwdOverride = scope?.cwd ?? undefined;
  return new Proxy(process, {
    get(target, prop, receiver) {
      if (prop === 'env') return effectiveEnv;
      if (prop === 'cwd') return () => cwdOverride ?? target.cwd();
      const value = Reflect.get(target, prop, receiver);
      return typeof value === 'function' ? value.bind(target) : value;
    },
  });
}

function makeContextView(scope, effectiveEnv) {
  const { dshHomePath, dshPath } = makePathHelpers(scope, effectiveEnv);
  const services = Object.assign(Object.create(null), scope?.services ?? {});
  const serviceNames = new Set(scope?.serviceNames ?? []);
  const ctxObj = Object.create(null);
  ctxObj.dshHomePath = dshHomePath;
  ctxObj.dshPath = dshPath;
  for (const [k, v] of Object.entries(services)) {
    ctxObj[k] = v;
  }
  ctxObj.get = (name) => {
    if (Object.prototype.hasOwnProperty.call(services, name)) return services[name];
    if (serviceNames.has(name)) return {};
    return undefined;
  };
  ctxObj.ctx = ctxObj;
  return { ctxObj, dshHomePath, dshPath, services, serviceNames };
}

const rawEval = new Function('__scope', '__expr', 'with (__scope) { return eval(__expr); }');

function handleEval(params) {
  const { expr, scope } = params;
  const effectiveEnv = Object.assign({}, process.env, scope?.env ?? {});
  const scopedProcess = makeScopedProcess(scope, effectiveEnv);
  const { ctxObj } = makeContextView(scope, effectiveEnv);
  const evalScope = new Proxy(ctxObj, {
    has(target, prop) {
      if (prop === 'process' || prop === 'ctx') return true;
      return prop in target;
    },
    get(target, prop) {
      if (prop === 'process') return scopedProcess;
      if (prop === 'ctx') return target;
      return target[prop];
    },
  });
  const value = rawEval(evalScope, expr);
  if (value === undefined) {
    return { value: null, isUndefined: true };
  }
  return { value: sanitizeJson(value), isUndefined: false };
}

function sanitizeJson(value) {
  if (value === undefined) return null;
  if (value === null || typeof value === 'boolean' || typeof value === 'number' || typeof value === 'string') {
    return value;
  }
  if (Array.isArray(value)) {
    return value.map((item) => sanitizeJson(item));
  }
  if (typeof value === 'object') {
    const out = {};
    for (const [k, v] of Object.entries(value)) {
      if (v !== undefined) out[k] = sanitizeJson(v);
    }
    return out;
  }
  return String(value);
}

function toBaseHref(baseUrl) {
  if (!baseUrl) return pathToFileURL(path.join(process.cwd(), '__cordis__.yml')).href;
  if (baseUrl.startsWith('file://')) return baseUrl;
  const resolved = path.resolve(baseUrl);
  const href = pathToFileURL(resolved).href;
  return href.endsWith('/') ? href : `${href}/`;
}

function resolveSpecifier(specifier, baseUrl) {
  if (specifier.startsWith('file://')) return specifier;
  const baseHref = toBaseHref(baseUrl);
  if (specifier.startsWith('./') || specifier.startsWith('../')) {
    return new URL(specifier, baseHref).href;
  }
  if (path.isAbsolute(specifier) || /^[A-Za-z]:[\\/]/.test(specifier)) {
    return pathToFileURL(specifier).href;
  }
  try {
    const req = createRequire(baseHref);
    return pathToFileURL(req.resolve(specifier)).href;
  } catch {
    return specifier;
  }
}

function isDirectModuleNotFound(error, resolvedTarget) {
  if (error?.code !== 'ERR_MODULE_NOT_FOUND' || typeof error.message !== 'string') return false;
  const [first] = error.message.split('\n');
  const match = first.match(/^Cannot find (?:module|package) '(.*)' imported from (.*)$/);
  if (!match) return true;
  const target = match[1];
  const resolvedPath = resolvedTarget.startsWith('file://') ? fileURLToPath(resolvedTarget) : resolvedTarget;
  return target === resolvedTarget || target === resolvedPath || resolvedPath.endsWith(target);
}

function unwrapExports(exports) {
  if (exports === null || exports === undefined) return exports;
  let mod = exports.default ?? exports;
  if (mod && mod.__esModule) mod = mod.default ?? mod;
  return mod;
}

function extractInject(raw) {
  if (!raw) return [];
  if (Array.isArray(raw)) return raw.filter((v) => typeof v === 'string');
  if (typeof raw === 'object') return Object.keys(raw);
  return [];
}

async function importPluginModule(specifier, baseUrl) {
  const target = resolveSpecifier(specifier, baseUrl);
  try {
    const ns = await import(target);
    return ns;
  } catch (error) {
    const kind = isDirectModuleNotFound(error, target) ? 'module_not_found' : 'import';
    const err = new Error(error?.message ?? String(error));
    err.__bridgeKind = kind;
    err.__bridgeSpecifier = specifier;
    err.stack = error?.stack;
    throw err;
  }
}

async function handleInspect(params) {
  const { specifier, baseUrl } = params;
  const ns = await importPluginModule(specifier, baseUrl);
  const plugin = unwrapExports(ns);
  const resolvedName = (typeof plugin?.name === 'string' && plugin.name)
    || (typeof ns?.name === 'string' && ns.name)
    || specifier;
  const declaredInject = extractInject(plugin?.inject ?? ns?.inject);
  return {
    resolvedName,
    declaredInject,
    hasDefaultExport: Boolean(ns && Object.prototype.hasOwnProperty.call(ns, 'default')),
  };
}

const activations = new Map();

async function runDisposers(activation) {
  const errors = [];
  let disposedEffects = 0;
  const disposers = activation.disposers.splice(0).reverse();
  for (const disposer of disposers) {
    try {
      await disposer();
      disposedEffects += 1;
    } catch (error) {
      errors.push(error?.message ?? String(error));
    }
  }
  return { disposedEffects, errors, logs: activation.logs.splice(0) };
}

function isClassConstructor(fn) {
  if (typeof fn !== 'function') return false;
  const src = Function.prototype.toString.call(fn);
  return /^class\s/.test(src);
}

async function handleActivate(params) {
  const { activationId, specifier, baseUrl, config, scope } = params;
  const ns = await importPluginModule(specifier, baseUrl);
  const plugin = unwrapExports(ns);
  const resolvedName = (typeof plugin?.name === 'string' && plugin.name)
    || (typeof ns?.name === 'string' && ns.name)
    || specifier;
  const declaredInject = extractInject(plugin?.inject ?? ns?.inject);

  const effectiveEnv = Object.assign({}, process.env, scope?.env ?? {});
  const { ctxObj, services } = makeContextView(scope, effectiveEnv);
  const providedServices = Object.create(null);
  const activation = {
    disposers: [],
    logs: [],
    active: true,
  };
  const pendingEffects = [];

  const registerDisposer = (fn) => {
    if (typeof fn !== 'function') return;
    if (!activation.active) {
      Promise.resolve().then(() => fn()).catch(() => {});
      return;
    }
    activation.disposers.push(fn);
  };

  const collectEffectResult = async (result) => {
    const resolved = await result;
    if (typeof resolved === 'function') {
      registerDisposer(resolved);
    } else if (resolved && typeof resolved[Symbol.iterator] === 'function') {
      for (const item of resolved) {
        if (typeof item === 'function') registerDisposer(item);
      }
    } else if (resolved && typeof resolved[Symbol.asyncIterator] === 'function') {
      for await (const item of resolved) {
        if (typeof item === 'function') registerDisposer(item);
      }
    }
  };

  const formatLog = (args) => args.map((a) => (typeof a === 'string' ? a : JSON.stringify(a))).join(' ');

  const pluginCtx = Object.assign(ctxObj, {
    provide(key, value) {
      if (!activation.active) throw new Error('INACTIVE_EFFECT');
      providedServices[key] = sanitizeJson(value);
      services[key] = value;
      ctxObj[key] = value;
      registerDisposer(() => {
        delete providedServices[key];
        delete services[key];
        delete ctxObj[key];
      });
      return () => {
        delete providedServices[key];
        delete services[key];
        delete ctxObj[key];
      };
    },
    effect(callback) {
      if (!activation.active) throw new Error('INACTIVE_EFFECT');
      const result = callback();
      if (result && (typeof result.then === 'function' || typeof result[Symbol.asyncIterator] === 'function')) {
        pendingEffects.push(collectEffectResult(result));
      } else if (typeof result === 'function') {
        registerDisposer(result);
      } else if (result && typeof result[Symbol.iterator] === 'function') {
        for (const item of result) {
          if (typeof item === 'function') registerDisposer(item);
        }
      }
      return () => {};
    },
    on(event, listener) {
      if (!activation.active) throw new Error('INACTIVE_EFFECT');
      if (event === 'dispose' && typeof listener === 'function') {
        registerDisposer(listener);
      }
      return () => {};
    },
    logger: {
      debug: (...args) => activation.logs.push({ level: 'debug', message: formatLog(args) }),
      info: (...args) => activation.logs.push({ level: 'info', message: formatLog(args) }),
      warn: (...args) => activation.logs.push({ level: 'warn', message: formatLog(args) }),
      error: (...args) => activation.logs.push({ level: 'error', message: formatLog(args) }),
    },
  });

  try {
    let applyResult;
    if (typeof plugin === 'function') {
      if (Object.prototype.hasOwnProperty.call(plugin, 'apply') && typeof plugin.apply === 'function') {
        applyResult = plugin.apply(pluginCtx, config);
      } else if (isClassConstructor(plugin)) {
        const instance = new plugin(pluginCtx, config);
        applyResult = instance?.[Symbol.for('cordis.init')]?.();
      } else {
        applyResult = plugin(pluginCtx, config);
      }
    } else if (plugin && typeof plugin.apply === 'function') {
      applyResult = plugin.apply(pluginCtx, config);
    } else {
      throw new TypeError(`invalid plugin export for ${specifier}: expected function, class, or { apply }`);
    }
    await applyResult;
    if (pendingEffects.length > 0) {
      await Promise.all(pendingEffects);
    }
  } catch (error) {
    activation.active = false;
    await runDisposers(activation);
    const err = new Error(error?.message ?? String(error));
    err.__bridgeKind = 'apply';
    err.stack = error?.stack;
    throw err;
  }

  activations.set(activationId, activation);
  return {
    activationId,
    resolvedName,
    declaredInject,
    providedServices,
    effectCount: activation.disposers.length,
    logs: activation.logs.splice(0),
  };
}

async function handleDispose(params) {
  const { activationId } = params;
  const activation = activations.get(activationId);
  if (!activation) {
    return { disposedEffects: 0, errors: [], logs: [] };
  }
  activations.delete(activationId);
  activation.active = false;
  return await runDisposers(activation);
}

async function handleShutdown() {
  const ids = Array.from(activations.keys()).reverse();
  for (const id of ids) {
    const activation = activations.get(id);
    activations.delete(id);
    if (activation) {
      activation.active = false;
      await runDisposers(activation);
    }
  }
  return {};
}

const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });

rl.on('line', async (line) => {
  if (!line.trim()) return;
  let req;
  try {
    req = JSON.parse(line);
  } catch (error) {
    writeRaw(JSON.stringify({ id: 0, ok: false, error: { kind: 'protocol', message: String(error) } }) + '\n');
    return;
  }
  const { id, method, params } = req;
  try {
    let result;
    if (method === 'eval') {
      result = handleEval(params);
    } else if (method === 'inspect') {
      result = await handleInspect(params);
    } else if (method === 'activate') {
      result = await handleActivate(params);
    } else if (method === 'dispose') {
      result = await handleDispose(params);
    } else if (method === 'shutdown') {
      result = await handleShutdown();
      writeRaw(JSON.stringify({ id, ok: true, result }) + '\n');
      process.exit(0);
    } else {
      throw new Error(`unknown bridge method: ${method}`);
    }
    writeRaw(JSON.stringify({ id, ok: true, result }) + '\n');
  } catch (error) {
    writeRaw(JSON.stringify({
      id,
      ok: false,
      error: {
        kind: error?.__bridgeKind ?? method,
        message: error?.message ?? String(error),
        stack: typeof error?.stack === 'string' ? error.stack : undefined,
        specifier: error?.__bridgeSpecifier,
      },
    }) + '\n');
  }
});
"#;
