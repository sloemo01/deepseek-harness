//! Shared launcher for ACP tests that drive an agent subprocess over JSON-RPC stdio.
//!
//! Ported from `packages/test-support/session-snapshot/src/launcher.ts`.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use dsh_cordis::js_bridge::{parse_entry_yaml, stringify_entry_yaml};
use dsh_prelude::anyhow::{Context as _, Result, anyhow};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Map, Value, json};
use dsh_prelude::tokio::io::{AsyncReadExt, AsyncWriteExt};
use dsh_prelude::tokio::process::{Child, ChildStdin, Command};
use dsh_prelude::tokio::sync::{Mutex, oneshot};
use dsh_prelude::tokio::task::JoinHandle;

const EXIT_MARKER_GRACE_MS: u64 = 250;
const PROXY_ENV_NAMES: [&str; 8] = [
    "http_proxy",
    "HTTP_PROXY",
    "https_proxy",
    "HTTPS_PROXY",
    "no_proxy",
    "NO_PROXY",
    "all_proxy",
    "ALL_PROXY",
];

/// Asynchronous permission callback used for `session/request_permission`.
pub type PermissionHandler =
    Arc<dyn Fn(Value) -> Pin<Box<dyn Future<Output = Result<Value>> + Send>> + Send + Sync>;

/// The source/built entry, profile patch, and workspace tsconfig an ACP test boots.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AgentUnderTest {
    /// The source bin entry; product suites use `apps/cli/src/bin.ts`.
    pub bin_script: String,
    /// Explicit built-mode entry for fixtures whose source path is not under `src/`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lib_bin_script: Option<String>,
    /// Base config or profile patch loaded by the bin.
    pub config_path: String,
    /// Named dsh profile; omitted only for test-only fake bins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The repo tsconfig whose paths resolve unbuilt workspace imports.
    pub tsconfig_path: String,
}

/// Options for one ACP test subprocess.
#[derive(Clone)]
pub struct AcpTestLaunchOptions {
    pub agent: AgentUnderTest,
    pub cwd: PathBuf,
    pub config_path: Option<String>,
    pub env: HashMap<String, String>,
    pub request_permission: Option<PermissionHandler>,
}

struct ClientInner {
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    pending: Mutex<HashMap<String, oneshot::Sender<Result<Value>>>>,
    next_id: AtomicU64,
    updates: Mutex<Vec<Value>>,
    stream_closed: AtomicBool,
}

/// Stable ACP methods used by the subprocess test harness.
#[derive(Clone)]
pub struct AcpTestClient {
    inner: Arc<ClientInner>,
}

impl AcpTestClient {
    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        if self.inner.stream_closed.load(Ordering::SeqCst) {
            return Err(anyhow!(
                "ACP test agent update stream closed before the request completed"
            ));
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let key = id.to_string();
        let (tx, rx) = oneshot::channel();
        self.inner.pending.lock().await.insert(key.clone(), tx);
        let frame = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        if let Err(error) = write_frame(&self.inner.stdin, &frame).await {
            self.inner.pending.lock().await.remove(&key);
            return Err(error);
        }
        rx.await
            .map_err(|_| anyhow!("ACP test agent closed before answering {method}"))?
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        write_frame(
            &self.inner.stdin,
            &json!({"jsonrpc":"2.0","method":method,"params":params}),
        )
        .await
    }

    /// ACP `initialize`.
    pub async fn initialize(&self, params: Value) -> Result<Value> {
        self.request("initialize", params).await
    }

    /// ACP `session/new`.
    pub async fn new_session(&self, params: Value) -> Result<Value> {
        self.request("session/new", params).await
    }

    /// ACP `session/list`.
    pub async fn list_sessions(&self, params: Value) -> Result<Value> {
        self.request("session/list", params).await
    }

    /// ACP `session/resume`.
    pub async fn resume_session(&self, params: Value) -> Result<Value> {
        self.request("session/resume", params).await
    }

    /// ACP `session/close`.
    pub async fn close_session(&self, params: Value) -> Result<Value> {
        self.request("session/close", params).await
    }

    /// ACP `session/set_config_option`.
    pub async fn set_session_config_option(&self, params: Value) -> Result<Value> {
        self.request("session/set_config_option", params).await
    }

    /// ACP `session/prompt`.
    pub async fn prompt(&self, params: Value) -> Result<Value> {
        self.request("session/prompt", params).await
    }

    /// ACP `session/cancel` notification.
    pub async fn cancel(&self, params: Value) -> Result<()> {
        self.notify("session/cancel", params).await
    }

    /// Session updates in receive order.
    pub async fn updates(&self) -> Vec<Value> {
        self.inner.updates.lock().await.clone()
    }

    /// Resolve when a future session update matches the predicate.
    pub async fn wait_for_update(&self, matches: impl Fn(&Value) -> bool + Send) -> Result<Value> {
        let start = self.inner.updates.lock().await.len();
        loop {
            {
                let updates = self.inner.updates.lock().await;
                for update in updates.iter().skip(start) {
                    if matches(update) {
                        return Ok(update.clone());
                    }
                }
            }
            if self.inner.stream_closed.load(Ordering::SeqCst) {
                return Err(anyhow!(
                    "ACP test agent update stream closed before a matching session update arrived",
                ));
            }
            dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }
}

async fn write_frame(stdin: &Arc<Mutex<Option<ChildStdin>>>, frame: &Value) -> Result<()> {
    let mut guard = stdin.lock().await;
    let Some(stdin) = guard.as_mut() else {
        return Err(anyhow!("ACP test agent stdin is closed"));
    };
    let bytes = serde_json::to_vec(frame)?;
    stdin.write_all(&bytes).await?;
    stdin.write_all(b"\n").await?;
    stdin.flush().await?;
    Ok(())
}

/// A running ACP test process and its captured client-side outputs.
pub struct LaunchedAcpTestAgent {
    child: Mutex<Child>,
    /// The SDK connection backed by the child's stdio.
    pub client: AcpTestClient,
    raw_stdout: Arc<Mutex<Vec<u8>>>,
    stderr: Arc<Mutex<Vec<u8>>>,
    stdout_task: Mutex<Option<JoinHandle<()>>>,
    stderr_task: Mutex<Option<JoinHandle<()>>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    closed: AtomicBool,
}

impl LaunchedAcpTestAgent {
    /// Decode all stdout bytes captured so far.
    pub async fn raw_stdout(&self) -> String {
        String::from_utf8_lossy(&self.raw_stdout.lock().await).into_owned()
    }

    /// Decode all stderr chunks captured so far.
    pub async fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.stderr.lock().await).into_owned()
    }

    /// Session updates in receive order.
    pub async fn updates(&self) -> Vec<Value> {
        self.client.updates().await
    }

    /// Resolve when a future session update matches the predicate.
    pub async fn wait_for_update(&self, matches: impl Fn(&Value) -> bool + Send) -> Result<Value> {
        self.client.wait_for_update(matches).await
    }

    /// Child process id while it is running.
    pub fn child_id(&self) -> Option<u32> {
        self.child.blocking_lock().id()
    }

    /// Whether the OS child marker is still absent.
    pub async fn is_running(&self) -> bool {
        self.child.lock().await.id().is_some()
    }

    /// Close the process and drain its streams and callbacks.
    pub async fn close(&self, sigkill: bool) -> Result<()> {
        if sigkill {
            let mut child = self.child.lock().await;
            if child.id().is_some() {
                child
                    .kill()
                    .await
                    .context("failed to kill ACP test agent")?;
            }
        } else {
            self.stdin.lock().await.take();
        }
        let status = {
            let mut child = self.child.lock().await;
            child.wait().await?
        };
        if let Some(task) = self.stdout_task.lock().await.take() {
            let _ = task.await;
        }
        if let Some(task) = self.stderr_task.lock().await.take() {
            let _ = task.await;
        }
        self.closed.store(true, Ordering::SeqCst);
        self.client
            .inner
            .stream_closed
            .store(true, Ordering::SeqCst);
        let _ = status;
        Ok(())
    }
}

fn resolve_mode(raw: Option<String>) -> Result<&'static str> {
    match raw.as_deref() {
        None | Some("") | Some("src") => Ok("src"),
        Some("lib") => Ok("lib"),
        Some(other) => Err(anyhow!(
            "DSH_EXAMPLE_MODE must be 'src' or 'lib', got {other:?}"
        )),
    }
}

fn to_lib_bin(src_bin: &str) -> Result<String> {
    let cut = src_bin
        .rfind("/src/")
        .map(|index| (index, '/'))
        .or_else(|| src_bin.rfind("\\src\\").map(|index| (index, '\\')));
    let Some((cut, separator)) = cut else {
        return Err(anyhow!(
            "resolveExampleLaunch: expected a \"/src/\" segment or Windows equivalent in bin path {src_bin:?}",
        ));
    };
    let marker_length = 5;
    let tail = src_bin[cut + marker_length..].replace(".ts", ".js");
    Ok(format!(
        "{}{}lib{}{tail}",
        &src_bin[..cut],
        separator,
        separator
    ))
}

fn resolve_path_from(cwd: &Path, value: &str) -> PathBuf {
    let path = PathBuf::from(value);
    if path.is_absolute() {
        path
    } else {
        cwd.join(path)
    }
}

fn replay_patch_path(source: &Path) -> PathBuf {
    let file = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let replacement = if file.ends_with("cordis.yml") {
        file.replace("cordis.yml", "cordis.snapshot.yml")
    } else if file.ends_with("cordis.yaml") {
        file.replace("cordis.yaml", "cordis.snapshot.yml")
    } else {
        file.to_string()
    };
    source.with_file_name(replacement)
}

fn bare_package_name(specifier: &str) -> Option<String> {
    if specifier.starts_with('.') || specifier.starts_with('/') || specifier.contains(':') {
        return None;
    }
    let mut parts = specifier.split('/');
    let first = parts.next().unwrap_or("");
    if first.starts_with('@') {
        let second = parts.next().unwrap_or("");
        Some(format!("{first}/{second}"))
    } else {
        Some(first.to_string())
    }
}

fn package_dir_from_patch(source: &Path, package_name: &str) -> Option<PathBuf> {
    for ancestor in source
        .parent()
        .unwrap_or_else(|| Path::new("/"))
        .ancestors()
    {
        let candidate = ancestor.join("node_modules").join(package_name);
        if candidate.join("package.json").exists() {
            return candidate.canonicalize().ok();
        }
    }
    None
}

fn link_profile_package(
    source: &Path,
    cwd: &Path,
    profile: &str,
    package_name: &str,
) -> Result<()> {
    let Some(package_dir) = package_dir_from_patch(source, package_name) else {
        return Ok(());
    };
    let link = cwd
        .join(".dsh")
        .join("profiles")
        .join(profile)
        .join("node_modules")
        .join(package_name);
    std::fs::create_dir_all(link.parent().unwrap())?;
    if link.exists() || link.symlink_metadata().is_ok() {
        if link.canonicalize().unwrap_or_else(|_| link.clone()) != package_dir {
            return Err(anyhow!(
                "snapshot profile package {package_name} resolves to two directories",
            ));
        }
        return Ok(());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(package_dir, link)?;
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(package_dir, link)?;
    Ok(())
}

fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file://");
    if !text.starts_with('/') {
        out.push('/');
    }
    for byte in text.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'.' | b'-' | b'_' | b'~' | b':' => {
                out.push(*byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Copy one authored patch into the launch cwd with relative plugin names made absolute.
pub fn materialize_profile_patch(
    source: impl AsRef<Path>,
    cwd: impl AsRef<Path>,
    profile: &str,
    target_dir: impl AsRef<Path>,
    index: usize,
) -> Result<PathBuf> {
    let source = source.as_ref();
    let cwd = cwd.as_ref();
    let parsed = parse_entry_yaml(&std::fs::read_to_string(source)?)
        .map_err(|error| anyhow!(error.to_string()))?
        .ok_or_else(|| {
            anyhow!(
                "snapshot profile patch must be a top-level array: {}",
                source.display()
            )
        })?;
    let Value::Array(mut patches) = parsed else {
        return Err(anyhow!(
            "snapshot profile patch must be a top-level array: {}",
            source.display(),
        ));
    };
    let base_dir = source.parent().unwrap_or_else(|| Path::new("."));
    let resolve_name = |value: &str| -> Result<String> {
        if let Some(package_name) = bare_package_name(value) {
            link_profile_package(source, cwd, profile, &package_name)?;
        }
        Ok(if value.starts_with("./") || value.starts_with("../") {
            file_url(
                &base_dir
                    .join(value)
                    .canonicalize()
                    .unwrap_or_else(|_| base_dir.join(value)),
            )
        } else {
            value.to_string()
        })
    };
    fn visit_entry(
        entry: &mut Map<String, Value>,
        resolve_name: &impl Fn(&str) -> Result<String>,
    ) -> Result<()> {
        if let Some(name) = entry
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string)
        {
            entry.insert("name".to_string(), Value::String(resolve_name(&name)?));
        }
        if entry.get("group") == Some(&Value::Bool(true)) {
            if let Some(children) = entry.get_mut("config").and_then(Value::as_array_mut) {
                for child in children {
                    if let Some(child) = child.as_object_mut() {
                        visit_entry(child, resolve_name)?;
                    }
                }
            }
        }
        Ok(())
    }
    for patch in &mut patches {
        let Some(patch_object) = patch.as_object_mut() else {
            continue;
        };
        if let Some(name) = patch_object
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string)
        {
            let resolved = resolve_name(&name)?;
            patch_object.insert("name".to_string(), Value::String(resolved));
        }
        if let Some(insert) = patch_object.get_mut("insert").and_then(Value::as_array_mut) {
            for entry in insert {
                if let Some(entry) = entry.as_object_mut() {
                    visit_entry(entry, &resolve_name)?;
                }
            }
        }
    }
    let basename = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("patch.yml");
    let target = target_dir.as_ref().join(format!("{index}-{basename}"));
    std::fs::write(&target, stringify_entry_yaml(&Value::Array(patches)))?;
    Ok(target)
}

fn profile_args(
    profile: &str,
    base_patch: &str,
    selected_patch: &str,
    snapshot_mode: Option<&str>,
    cwd: &Path,
) -> Result<Vec<String>> {
    let base = resolve_path_from(cwd, base_patch);
    let selected = resolve_path_from(cwd, selected_patch);
    let patch_paths = if snapshot_mode == Some("replay") {
        vec![base, replay_patch_path(&selected)]
    } else {
        let mut paths = vec![base];
        if !paths.contains(&selected) {
            paths.push(selected);
        }
        paths
    };
    let materialized_root = cwd.join(".dsh-profile-patches");
    std::fs::create_dir_all(&materialized_root)?;
    let materialized_dir = tempfile::Builder::new()
        .prefix("launch-")
        .tempdir_in(&materialized_root)?
        .keep();
    let mut args = vec!["--profile".to_string(), profile.to_string()];
    for (index, patch) in patch_paths.iter().enumerate() {
        let materialized =
            materialize_profile_patch(patch, cwd, profile, &materialized_dir, index)?;
        args.push("--patch".to_string());
        args.push(materialized.to_string_lossy().into_owned());
    }
    Ok(args)
}

fn resolve_tsx_import(start: &Path, esm: bool) -> String {
    for ancestor in start.ancestors() {
        let package = ancestor.join("node_modules").join("tsx");
        if package.join("package.json").exists() {
            let file = if esm { "esm.mjs" } else { "index.mjs" };
            for candidate in [
                package.join(file),
                package.join("dist").join(file),
                package.join("esm").join("index.mjs"),
            ] {
                if candidate.exists() {
                    return file_url(&candidate);
                }
            }
            return "tsx/esm".to_string();
        }
    }
    if esm {
        "tsx/esm".to_string()
    } else {
        "tsx".to_string()
    }
}

/// Boot an ACP agent subprocess and connect an SDK client to its stdio.
pub async fn launch_acp_test_agent(options: AcpTestLaunchOptions) -> Result<LaunchedAcpTestAgent> {
    let agent = options.agent.clone();
    let cwd = options.cwd.clone();
    let selected_config = options
        .config_path
        .clone()
        .unwrap_or(agent.config_path.clone());
    let snapshot_mode = options.env.get("DSH_SNAPSHOT").cloned();
    let config_args = if let Some(profile) = &agent.profile {
        profile_args(
            profile,
            &agent.config_path,
            &selected_config,
            snapshot_mode.as_deref(),
            &cwd,
        )?
    } else {
        vec!["--config".to_string(), selected_config]
    };
    let mode = resolve_mode(
        options
            .env
            .get("DSH_EXAMPLE_MODE")
            .cloned()
            .or_else(|| std::env::var("DSH_EXAMPLE_MODE").ok()),
    )?;
    let mut env = options.env.clone();
    env.insert(
        "DSH_HOME".to_string(),
        cwd.join(".dsh").to_string_lossy().into_owned(),
    );
    env.insert(
        "DSH_AGENTS_HOME".to_string(),
        cwd.join(".agents").to_string_lossy().into_owned(),
    );
    for name in PROXY_ENV_NAMES {
        env.remove(name);
    }
    let mut command = Command::new("node");
    if mode == "src" {
        if agent.tsconfig_path.is_empty() {
            return Err(anyhow!(
                "resolveExampleLaunch: 'src' mode needs tsconfigPath for the workspace paths map."
            ));
        }
        env.insert("TSX_TSCONFIG_PATH".to_string(), agent.tsconfig_path.clone());
        command.arg("--import");
        command.arg(resolve_tsx_import(
            Path::new(&agent.bin_script),
            agent.profile.is_some(),
        ));
        command.arg(&agent.bin_script);
    } else {
        command.arg(
            agent
                .lib_bin_script
                .clone()
                .unwrap_or(to_lib_bin(&agent.bin_script)?),
        );
    }
    command.args(config_args);
    command.current_dir(&cwd);
    command.envs(std::env::vars().chain(env.clone().into_iter()));
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.kill_on_drop(true);
    let mut child = command.spawn().context("failed to spawn ACP test agent")?;
    let stdin_pipe = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("ACP test agent lacks stdin"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("ACP test agent lacks stdout"))?;
    let mut stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| anyhow!("ACP test agent lacks stderr"))?;
    let stdin = Arc::new(Mutex::new(Some(stdin_pipe)));

    let inner = Arc::new(ClientInner {
        stdin: stdin.clone(),
        pending: Mutex::new(HashMap::new()),
        next_id: AtomicU64::new(1),
        updates: Mutex::new(Vec::new()),
        stream_closed: AtomicBool::new(false),
    });
    let client = AcpTestClient {
        inner: inner.clone(),
    };
    let raw_stdout_reader = Arc::new(Mutex::new(Vec::new()));
    let stderr_capture = Arc::new(Mutex::new(Vec::new()));

    let stdout_inner = inner.clone();
    let stdout_permission = options.request_permission.clone().unwrap_or_else(|| {
        Arc::new(|_params| Box::pin(async { Ok(json!({"outcome":{"outcome":"cancelled"}})) }))
    });
    let stdout_stdin = stdin.clone();
    let raw_for_task = raw_stdout_reader.clone();
    let stdout_task = dsh_prelude::tokio::spawn(async move {
        let mut pending_line = Vec::<u8>::new();
        let mut buf = [0u8; 8192];
        loop {
            let count = match stdout.read(&mut buf).await {
                Ok(0) => break,
                Ok(count) => count,
                Err(_) => break,
            };
            raw_for_task.lock().await.extend_from_slice(&buf[..count]);
            pending_line.extend_from_slice(&buf[..count]);
            while let Some(position) = pending_line.iter().position(|byte| *byte == b'\n') {
                let line = pending_line.drain(..=position).collect::<Vec<_>>();
                let Ok(text) = std::str::from_utf8(&line) else {
                    continue;
                };
                let trimmed = text.trim_end_matches(['\r', '\n']);
                if trimmed.trim().is_empty() {
                    continue;
                }
                let Ok(frame) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                let Some(object) = frame.as_object() else {
                    continue;
                };
                if object.get("method").and_then(Value::as_str) == Some("session/update") {
                    if let Some(update) = object
                        .get("params")
                        .and_then(Value::as_object)
                        .and_then(|params| params.get("update"))
                    {
                        stdout_inner.updates.lock().await.push(update.clone());
                    }
                }
                if object.get("method").is_some() {
                    if object.get("method").and_then(Value::as_str)
                        == Some("session/request_permission")
                    {
                        if let Some(id) = object.get("id").cloned() {
                            let params = object.get("params").cloned().unwrap_or(Value::Null);
                            let result = match stdout_permission(params).await {
                                Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
                                Err(error) => {
                                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32603,"message":error.to_string()}})
                                }
                            };
                            let _ = write_frame(&stdout_stdin, &result).await;
                        }
                    } else if let Some(id) = object.get("id").cloned() {
                        let result = json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}});
                        let _ = write_frame(&stdout_stdin, &result).await;
                    }
                } else if let Some(id) = object.get("id") {
                    let key = match id {
                        Value::Number(number) => number.to_string(),
                        other => serde_json::to_string(other).unwrap_or_default(),
                    };
                    if let Some(tx) = stdout_inner.pending.lock().await.remove(&key) {
                        let result = if let Some(error) = object.get("error") {
                            Err(anyhow!(
                                error
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("JSON-RPC error")
                                    .to_string()
                            ))
                        } else {
                            Ok(object.get("result").cloned().unwrap_or(Value::Null))
                        };
                        let _ = tx.send(result);
                    }
                }
            }
        }
        stdout_inner.stream_closed.store(true, Ordering::SeqCst);
        for (_, tx) in stdout_inner.pending.lock().await.drain() {
            let _ = tx.send(Err(anyhow!(
                "ACP test agent update stream closed before the request completed"
            )));
        }
    });

    let stderr_for_task = stderr_capture.clone();
    let stderr_task = dsh_prelude::tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        loop {
            match stderr_pipe.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(count) => stderr_for_task
                    .lock()
                    .await
                    .extend_from_slice(&buf[..count]),
            }
        }
    });

    let launched = LaunchedAcpTestAgent {
        child: Mutex::new(child),
        client,
        raw_stdout: raw_stdout_reader,
        stderr: stderr_capture,
        stdout_task: Mutex::new(Some(stdout_task)),
        stderr_task: Mutex::new(Some(stderr_task)),
        stdin,
        closed: AtomicBool::new(false),
    };
    Ok(launched)
}
