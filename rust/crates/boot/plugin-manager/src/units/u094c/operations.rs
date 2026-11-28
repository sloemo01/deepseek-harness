//! Shared profile package operations used by `dsh plugin` and the running manager.
//!
//! The implementation is native Rust. Process execution, cancellation, output
//! capture, active-run records, profile restoration, compatibility rejection,
//! and registry lookups are real; Loader/HMR integration remains behind the
//! manager facade in `u094b`.

use super::run_tree::{
    RunTree, RunTreeInternals, await_tree_gone, leads_own_group, node_platform, tree_alive,
};
use super::types::{
    ExpectedPackage, IncompatiblePlugin, InstallLogStream, PackageResult, PackageUnmet,
    RegistryValue,
};
use crate::units::u094b::install_failure::{InstallFailureFacts, classify_install_failure};
use crate::units::u094b::install_spec::{ParsedInstallSpec, parse_install_spec};
use dsh_boot_app_boot::units::u093a::compose_entries;
use dsh_boot_app_boot::units::u093a::env::is_bootstrap_only;
use dsh_boot_app_boot::units::u093a::{
    ProfileManifest, assert_bundle_platform, bundle_patch_paths, evaluate_plugin_compatibility,
    init_profile, load_overlay_patches, read_profile_manifest, read_profile_version_exemptions,
    resolve_bundle_dir, resolve_profile_dir,
};
use dsh_prelude::tokio::{
    self,
    io::{AsyncRead, AsyncReadExt},
    process::Command,
};
use dsh_prelude::uuid::Uuid;
use dsh_util_atomic_write::{
    FileLockOptions, WriteFileAtomicOptions, with_file_lock, write_file_atomic,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

pub const DRAIN_AFTER_EXIT_MS: u64 = 2_000;
pub const LOOKUP_TIMEOUT_MS: u64 = 20_000;

/// Cooperative cancellation token shared by one package operation.
#[derive(Debug, Clone, Default)]
pub struct OperationCancellation {
    cancelled: Arc<AtomicBool>,
}

impl OperationCancellation {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Profile and invocation locations supplied by the launcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageOperationContext {
    pub profile: String,
    pub dir: Option<PathBuf>,
    pub install_anchor: PathBuf,
    pub cwd: PathBuf,
    pub home: Option<PathBuf>,
}

impl PackageOperationContext {
    pub fn profile_dir(&self) -> Result<PathBuf, String> {
        match (&self.dir, &self.home) {
            (Some(dir), _) => Ok(dir.clone()),
            (None, Some(home)) => resolve_profile_dir(&self.profile, home),
            (None, None) => Err("dsh: a profile directory or home directory is required".into()),
        }
    }
}

/// Output and cancellation policy for one pnpm operation.
pub struct PackageOperationOptions {
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub execution: String,
    pub cancellation: Option<OperationCancellation>,
    pub output_bytes: usize,
    pub on_output: Option<Arc<dyn Fn(&str, InstallLogStream) + Send + Sync>>,
    pub activate_new_bundles: Option<bool>,
    pub lock_wait_ms: Option<u64>,
    pub idle_timeout_ms: Option<u64>,
    pub lookup_timeout_ms: Option<u64>,
    pub expected: Option<ExpectedPackage>,
    /// Runtime version used by the compatibility evaluator. The application
    /// integration supplies its real package version; `0.0.0` matches the
    /// migration crate default when no embedder wires one.
    pub runtime_version: String,
}

impl Default for PackageOperationOptions {
    fn default() -> Self {
        Self {
            command: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            execution: "service".into(),
            cancellation: None,
            output_bytes: 16_384,
            on_output: None,
            activate_new_bundles: None,
            lock_wait_ms: None,
            idle_timeout_ms: None,
            lookup_timeout_ms: None,
            expected: None,
            runtime_version: "0.0.0".into(),
        }
    }
}

fn command_name(options: &PackageOperationOptions) -> String {
    options.command.clone().unwrap_or_else(|| "pnpm".into())
}

/// Resolve relative `file:`/`link:` specs against the caller's directory, never the profile.
pub fn anchor_path_spec(argument: &str, cwd: &Path) -> String {
    let (prefix, path) = argument
        .strip_prefix("file:")
        .map(|rest| ("file:", rest))
        .or_else(|| argument.strip_prefix("link:").map(|rest| ("link:", rest)))
        .unwrap_or(("", argument));
    if path != "."
        && path != ".."
        && !path.starts_with("./")
        && !path.starts_with("../")
        && !path.starts_with(".\\")
        && !path.starts_with("..\\")
    {
        return argument.to_owned();
    }
    let joined = cwd.join(path);
    let mut normalized = PathBuf::new();
    for component in joined.components() {
        match component {
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            std::path::Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    format!("{}{}", prefix, normalized.display())
}

/// Read bundle metadata without loading provider code.
pub fn bundle_manifest(
    name: &str,
    dir: &Path,
    anchor: &Path,
) -> Result<Option<ProfileManifest>, String> {
    let package_dir = resolve_bundle_dir("dsh", name, anchor, dir)?;
    let manifest = read_profile_manifest("dsh", &package_dir)?;
    let has_patch = manifest
        .dsh
        .as_ref()
        .and_then(|dsh| dsh.get("bundle"))
        .and_then(|bundle| bundle.get("patch"))
        .is_some();
    Ok(has_patch.then_some(manifest))
}

/// Atomically save a profile manifest while retaining unrelated fields.
pub async fn save_manifest(dir: &Path, manifest: &ProfileManifest) -> std::io::Result<()> {
    let text = format!(
        "{}\n",
        serde_json::to_string_pretty(manifest).unwrap_or_else(|_| "{}".into())
    );
    write_file_atomic(
        dir.join("package.json"),
        text,
        WriteFileAtomicOptions {
            mode: 0o600,
            dir_mode: None,
        },
    )
    .await
}

fn optional_file(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn run_record_path(dir: &Path) -> PathBuf {
    dir.join(".plugin-manager").join("run.json")
}

async fn record_run(dir: &Path, tree: RunTree) -> Result<(), String> {
    if tree.pid.is_none() {
        return Ok(());
    }
    write_file_atomic(
        run_record_path(dir),
        format!(
            "{}\n",
            serde_json::to_string(&tree).map_err(|e| e.to_string())?
        ),
        WriteFileAtomicOptions {
            mode: 0o600,
            dir_mode: Some(0o700),
        },
    )
    .await
    .map_err(|e| e.to_string())
}

async fn active_recorded_run(dir: &Path) -> Result<Option<String>, String> {
    let path = run_record_path(dir);
    let Some(text) = optional_file(&path)? else {
        return Ok(None);
    };
    let tree = serde_json::from_str::<RunTree>(&text)
        .ok()
        .filter(|tree| tree.pid.is_some_and(|pid| pid > 0));
    let Some(tree) = tree else {
        return Ok(Some(format!(
            "dsh: {} does not name a package run; delete it once no earlier package operation is still running in this profile\n",
            path.display()
        )));
    };
    let internals = RunTreeInternals::default();
    await_tree_gone(tree, &internals).await;
    if tree_alive(tree, &internals) {
        let pid = tree.pid.unwrap_or_default();
        return Ok(Some(format!(
            "dsh: process {pid}, started by an earlier package operation whose own process ended, is still running in this profile; wait for it or stop it, then retry. If process {pid} is not that package run, delete {}.\n",
            path.display()
        )));
    }
    let _ = tokio::fs::remove_file(path).await;
    Ok(None)
}

/// pnpm can install plugins through any direct-dependency field.
pub fn direct_dependencies(manifest: &ProfileManifest) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(dev) = manifest
        .extra
        .get("devDependencies")
        .and_then(Value::as_object)
    {
        for (name, spec) in dev {
            if let Some(spec) = spec.as_str() {
                out.insert(name.clone(), spec.to_owned());
            }
        }
    }
    if let Some(dependencies) = &manifest.dependencies {
        out.extend(dependencies.clone());
    }
    if let Some(optional) = &manifest.optional_dependencies {
        out.extend(optional.clone());
    }
    out
}

const INSTALL_COMMANDS: [&str; 3] = ["add", "install", "i"];

fn named_specs(args: &[String]) -> Vec<String> {
    let Some(index) = args.iter().position(|argument| !argument.starts_with('-')) else {
        return Vec::new();
    };
    if !INSTALL_COMMANDS.contains(&args[index].as_str()) {
        return Vec::new();
    }
    args[index + 1..]
        .iter()
        .filter(|argument| !argument.starts_with('-'))
        .cloned()
        .collect()
}

fn operation_environment(options: &PackageOperationOptions) -> BTreeMap<String, String> {
    let mut environment = BTreeMap::new();
    for (key, value) in std::env::vars() {
        if options.execution == "cli" || is_bootstrap_only(&key) {
            environment.insert(key, value);
        }
    }
    environment.extend(options.env.clone());
    environment
}

fn incompatible_plugin(
    issue: dsh_boot_app_boot::units::u093a::PluginCompatibility,
) -> IncompatiblePlugin {
    IncompatiblePlugin {
        name: issue.name,
        version: issue.version,
        runtime_version: issue.runtime_version,
        requirements: issue.requirements,
    }
}

async fn execute_view(
    dir: &Path,
    command: &str,
    prefix: &[String],
    env: &BTreeMap<String, String>,
    args: &[String],
    timeout_ms: u64,
) -> std::io::Result<std::process::Output> {
    let mut process = Command::new(command);
    process
        .args(prefix)
        .args(args)
        .current_dir(dir)
        .env_clear()
        .envs(env)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let child = process.spawn()?;
    tokio::time::timeout(Duration::from_millis(timeout_ms), child.wait_with_output())
        .await
        .unwrap_or_else(|_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("pnpm view timed out after {timeout_ms}ms"),
            ))
        })
}

/// The manifest a named path or registry spec would install, when it can be read without installing.
pub async fn named_spec_manifest(
    dir: &Path,
    spec: &str,
    options: &PackageOperationOptions,
    environment: &BTreeMap<String, String>,
    flags: &[String],
) -> Result<Option<Value>, String> {
    let parsed = parse_install_spec(spec).map_err(|error| error.to_string())?;
    match parsed {
        ParsedInstallSpec::Path { path, .. } => {
            let filename = Path::new(&path).join("package.json");
            if !filename.exists() {
                return Ok(None);
            }
            let text = fs::read_to_string(filename).map_err(|e| e.to_string())?;
            serde_json::from_str(&text)
                .map(Some)
                .map_err(|e| e.to_string())
        }
        ParsedInstallSpec::Registry { spec, .. } => {
            let args: Vec<String> = [
                vec![
                    "view".into(),
                    spec,
                    "name".into(),
                    "version".into(),
                    "engines".into(),
                    "peerDependencies".into(),
                    "--json".into(),
                ],
                flags.to_vec(),
                vec!["--config.fetch-retries=0".into()],
            ]
            .concat();
            let output = execute_view(
                dir,
                &command_name(options),
                &options.args,
                environment,
                &args,
                options.lookup_timeout_ms.unwrap_or(LOOKUP_TIMEOUT_MS),
            )
            .await
            .map_err(|e| e.to_string())?;
            if !output.status.success() {
                return Ok(None);
            }
            let value: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
            Ok(Some(match value {
                Value::Array(mut rows) => rows.pop().unwrap_or(Value::Null),
                value => value,
            }))
        }
        _ => Ok(None),
    }
}

#[derive(Default)]
struct CapturedOutput {
    bytes: Vec<u8>,
    truncated: bool,
}

fn append_limited(captured: &mut CapturedOutput, bytes: &[u8], limit: usize) {
    captured.bytes.extend_from_slice(bytes);
    if captured.bytes.len() > limit {
        let extra = captured.bytes.len() - limit;
        captured.bytes.drain(..extra);
        captured.truncated = true;
    }
}

fn terminate_tree(pid: Option<u32>, grouped: bool) {
    #[cfg(unix)]
    if let Some(pid) = pid {
        let target = if grouped { -(pid as i32) } else { pid as i32 };
        unsafe {
            libc::kill(target, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, grouped);
    }
}

struct SpawnedRun {
    exit_code: i32,
    spawn_error: Option<String>,
    spawn_enoent: bool,
}

async fn run_captured_process(
    dir: &Path,
    command: &str,
    prefix: &[String],
    args: &[String],
    environment: &BTreeMap<String, String>,
    options: &PackageOperationOptions,
    log_file: Arc<Mutex<fs::File>>,
) -> Result<(SpawnedRun, CapturedOutput, bool), String> {
    let cli = options.execution == "cli";
    let mut process = Command::new(command);
    process
        .args(prefix)
        .args(args)
        .current_dir(dir)
        .env_clear()
        .envs(environment)
        .stdin(if cli {
            std::process::Stdio::inherit()
        } else {
            std::process::Stdio::null()
        })
        .stdout(if cli {
            std::process::Stdio::inherit()
        } else {
            std::process::Stdio::piped()
        })
        .stderr(if cli {
            std::process::Stdio::inherit()
        } else {
            std::process::Stdio::piped()
        });
    #[cfg(unix)]
    if !cli {
        process.process_group(0);
    }
    let grouped = leads_own_group(&options.execution, node_platform());
    let mut child = match process.spawn() {
        Ok(child) => child,
        Err(error) => {
            let text = format!("spawn {command} {error}");
            if let Ok(mut file) = log_file.lock() {
                let _ = file.write_all(text.as_bytes());
            }
            let mut captured = CapturedOutput::default();
            append_limited(&mut captured, text.as_bytes(), options.output_bytes);
            return Ok((
                SpawnedRun {
                    exit_code: if error.kind() == std::io::ErrorKind::NotFound {
                        127
                    } else {
                        1
                    },
                    spawn_error: Some(text),
                    spawn_enoent: error.kind() == std::io::ErrorKind::NotFound,
                },
                captured,
                false,
            ));
        }
    };
    let pid = child.id();
    let _ = record_run(
        dir,
        RunTree {
            pid: pid.map(|pid| pid as i32),
            grouped,
        },
    )
    .await;
    let cancelled = Arc::new(AtomicBool::new(false));
    let stalled = Arc::new(AtomicBool::new(false));
    if let Some(token) = options.cancellation.clone() {
        let cancelled = cancelled.clone();
        std::thread::spawn(move || {
            while !token.is_cancelled() {
                if cancelled.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            terminate_tree(pid, grouped);
        });
    }
    let last_activity = Arc::new(Mutex::new(Instant::now()));
    if let Some(idle_ms) = options.idle_timeout_ms.filter(|_| !cli) {
        let stalled = stalled.clone();
        let done = cancelled.clone();
        let last_monitor = last_activity.clone();
        std::thread::spawn(move || {
            loop {
                if stalled.load(Ordering::SeqCst) || done.load(Ordering::SeqCst) {
                    return;
                }
                if last_monitor
                    .lock()
                    .map(|last| last.elapsed() >= Duration::from_millis(idle_ms))
                    .unwrap_or(false)
                {
                    stalled.store(true, Ordering::SeqCst);
                    terminate_tree(pid, grouped);
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        });
    }

    let captured = Arc::new(Mutex::new(CapturedOutput::default()));
    let mut readers = Vec::new();
    type ChildStream = Pin<Box<dyn AsyncRead + Send>>;
    let stdout: Option<ChildStream> = child
        .stdout
        .take()
        .map(|stream| Box::pin(stream) as ChildStream);
    let stderr: Option<ChildStream> = child
        .stderr
        .take()
        .map(|stream| Box::pin(stream) as ChildStream);
    for (stream, kind) in [
        (stdout, InstallLogStream::Stdout),
        (stderr, InstallLogStream::Stderr),
    ] {
        let Some(mut stream) = stream else { continue };
        let captured = captured.clone();
        let log_file = log_file.clone();
        let callback = options.on_output.clone();
        let limit = options.output_bytes;
        let last_activity = last_activity.clone();
        readers.push(tokio::spawn(async move {
            let mut buffer = [0_u8; 8192];
            loop {
                match stream.read(&mut buffer).await {
                    Ok(0) => break,
                    Ok(count) => {
                        let chunk = &buffer[..count];
                        if let Ok(mut file) = log_file.lock() {
                            let _ = file.write_all(chunk);
                        }
                        if let Ok(mut output) = captured.lock() {
                            append_limited(&mut output, chunk, limit);
                        }
                        if let Ok(mut last) = last_activity.lock() {
                            *last = Instant::now();
                        }
                        if let Some(callback) = &callback {
                            callback(&String::from_utf8_lossy(chunk), kind);
                        }
                    }
                    Err(_) => break,
                }
            }
        }));
    }
    let status = child.wait().await.map_err(|e| e.to_string());
    cancelled.store(true, Ordering::SeqCst);
    let drain_deadline = Instant::now() + Duration::from_millis(DRAIN_AFTER_EXIT_MS);
    for reader in readers {
        let remaining = drain_deadline.saturating_duration_since(Instant::now());
        let _ = tokio::time::timeout(remaining, reader).await;
    }
    let exit_code = match status {
        Ok(status) => status.code().unwrap_or(1),
        Err(_) => 1,
    };
    let output = captured
        .lock()
        .map(|output| CapturedOutput {
            bytes: output.bytes.clone(),
            truncated: output.truncated,
        })
        .unwrap_or_default();
    Ok((
        SpawnedRun {
            exit_code,
            spawn_error: None,
            spawn_enoent: false,
        },
        output,
        stalled.load(Ordering::SeqCst),
    ))
}

fn warning_for_issue(issue: &dsh_boot_app_boot::units::u093a::PluginCompatibility) -> String {
    dsh_boot_app_boot::units::u093a::plugin_compatibility_warning(issue)
}

fn compatibility_issue(
    manifest: &Value,
    exemptions: &BTreeMap<String, Vec<String>>,
    runtime_version: &str,
) -> Result<Option<IncompatiblePlugin>, String> {
    Ok(
        evaluate_plugin_compatibility(manifest, exemptions, runtime_version)?
            .filter(|issue| !issue.exempted)
            .map(incompatible_plugin),
    )
}

fn manifest_value(manifest: &ProfileManifest) -> Value {
    serde_json::to_value(manifest).unwrap_or(Value::Null)
}

fn selected_bundles(manifest: &ProfileManifest) -> Vec<String> {
    manifest.bundles()
}

fn patch_files_validate(package_dir: &Path, manifest: &ProfileManifest) -> Result<(), String> {
    if let Some(bundle) = manifest.bundle() {
        for file in bundle_patch_paths(package_dir, bundle)? {
            load_overlay_patches("dsh", &file)?;
        }
    }
    Ok(())
}

fn bundle_component_manifests(
    manifest: &ProfileManifest,
    package_dir: &Path,
    anchor: &Path,
) -> Vec<ProfileManifest> {
    let Some(bundle) = manifest.bundle() else {
        return Vec::new();
    };
    let Ok(paths) = bundle_patch_paths(package_dir, bundle) else {
        return Vec::new();
    };
    let mut patches = Vec::new();
    for file in paths {
        if let Ok(mut rows) = load_overlay_patches("dsh", &file) {
            patches.append(&mut rows);
        }
    }
    let inserted: Vec<Value> = patches
        .iter()
        .filter(|patch| patch.get("insert").is_some())
        .cloned()
        .collect();
    let mut names = BTreeSet::new();
    fn visit(row: &Value, names: &mut BTreeSet<String>) {
        if row.get("group").and_then(Value::as_bool) == Some(true) {
            if let Some(children) = row.get("config").and_then(Value::as_array) {
                for child in children {
                    visit(child, names);
                }
            }
        }
        let Some(name) = row.get("name").and_then(Value::as_str) else {
            return;
        };
        if name.starts_with('.') || name.starts_with('/') || name.contains(':') {
            return;
        }
        let parts: Vec<&str> = name.split('/').collect();
        let count = if name.starts_with('@') { 2 } else { 1 };
        names.insert(parts[..count.min(parts.len())].join("/"));
    }
    for row in compose_entries(&[inserted]) {
        visit(&row, &mut names);
    }
    names
        .into_iter()
        .filter_map(|name| {
            let dir = resolve_bundle_dir("dsh", &name, anchor, package_dir).ok()?;
            read_profile_manifest("dsh", &dir).ok()
        })
        .collect()
}

fn restore_files(files: &[(PathBuf, Option<String>)]) -> Result<(), String> {
    for (path, content) in files {
        match content {
            Some(content) => {
                let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                fs::write(path, content).map_err(|e| e.to_string())?;
            }
            None => {
                let _ = fs::remove_file(path);
            }
        }
    }
    Ok(())
}

async fn reconcile_activation(
    before: &ProfileManifest,
    dir: &Path,
    anchor: &Path,
    options: &PackageOperationOptions,
) -> Result<Vec<String>, String> {
    let mut after = read_profile_manifest("dsh", dir)?;
    let dependencies: Vec<String> = after
        .dependencies
        .as_ref()
        .map(|d| d.keys().cloned().collect())
        .unwrap_or_default();
    let before_deps: BTreeSet<String> = before
        .dependencies
        .as_ref()
        .map(|d| d.keys().cloned().collect())
        .unwrap_or_default();
    let previous = after.bundles();
    let mut unsupported = Vec::new();
    let mut bundles: Vec<String> = previous
        .iter()
        .filter(|name| {
            if !before_deps.contains(*name) && !dependencies.contains(*name) {
                return true;
            }
            dependencies.contains(*name)
                && matches!(bundle_manifest(name, dir, anchor), Ok(Some(_)))
        })
        .cloned()
        .collect();
    for name in dependencies {
        if before_deps.contains(&name) {
            continue;
        }
        let metadata = bundle_manifest(&name, dir, anchor)?;
        let Some(metadata) = metadata else {
            if let Some(callback) = &options.on_output {
                callback(
                    &format!(
                        "dsh: warning: {name} declares no dsh.bundle — installed as a plain dependency, not a profile layer\n"
                    ),
                    InstallLogStream::Stderr,
                );
            }
            continue;
        };
        let bundle = metadata.bundle().cloned().unwrap_or(Value::Null);
        if let Err(error) = assert_bundle_platform(bundle.get("platforms"), node_platform()) {
            unsupported.push(format!("{name}: {error}"));
            continue;
        }
        let package_dir = resolve_bundle_dir("dsh", &name, anchor, dir)?;
        patch_files_validate(&package_dir, &metadata)?;
        if !bundles.contains(&name) {
            bundles.push(name);
        }
    }
    if !unsupported.is_empty() {
        return Ok(unsupported);
    }
    if previous == bundles {
        return Ok(Vec::new());
    }
    after = after.with_bundles(&bundles);
    save_manifest(dir, &after)
        .await
        .map_err(|e| e.to_string())?;
    Ok(Vec::new())
}

/// Execute pnpm inside a profile whose caller already holds the profile write lock.
pub async fn run_profile_pnpm(
    context: &PackageOperationContext,
    args: &[String],
    options: &PackageOperationOptions,
) -> Result<PackageResult, String> {
    let dir = context.profile_dir()?;
    let active = active_recorded_run(&dir).await?;
    let log_root = dir.join(".plugin-manager").join("logs");
    fs::create_dir_all(&log_root).map_err(|e| e.to_string())?;
    let log_dir = log_root.join(format!("operation-{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&log_dir).map_err(|e| e.to_string())?;
    let log_path = log_dir.join("pnpm.log");
    let log_file = Arc::new(Mutex::new(
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&log_path)
            .map_err(|e| e.to_string())?,
    ));
    if let Some(active) = active {
        if let Ok(mut file) = log_file.lock() {
            let _ = file.write_all(active.as_bytes());
        }
        if let Some(callback) = &options.on_output {
            callback(&active, InstallLogStream::Stderr);
        }
        let truncated = active.len() > options.output_bytes;
        let start = active.len().saturating_sub(options.output_bytes);
        return Ok(PackageResult::new(
            1,
            String::from_utf8_lossy(&active.as_bytes()[start..]).into_owned(),
            truncated,
            log_path.display().to_string(),
        ));
    }

    let before = read_profile_manifest("dsh", &dir)?;
    let saved_files = ["package.json", "pnpm-lock.yaml"]
        .iter()
        .map(|name| Ok((dir.join(name), optional_file(&dir.join(name))?)))
        .collect::<Result<Vec<_>, String>>()?;
    let before_dependencies = direct_dependencies(&before);
    let installed_before: BTreeMap<String, Option<String>> = before_dependencies
        .keys()
        .map(|name| {
            Ok((
                name.clone(),
                optional_file(&dir.join("node_modules").join(name).join("package.json"))?,
            ))
        })
        .collect::<Result<_, String>>()?;
    let environment = operation_environment(options);
    let exemptions = read_profile_version_exemptions(&dir);
    let registry_flags: Vec<String> = args
        .iter()
        .filter(|arg| arg.starts_with("--registry="))
        .cloned()
        .collect();
    let mut preflight = Vec::new();
    let mut incompatible = Vec::new();
    for raw in named_specs(args) {
        let anchored = anchor_path_spec(&raw, &context.cwd);
        if let Ok(Some(manifest)) =
            named_spec_manifest(&dir, &anchored, options, &environment, &registry_flags).await
        {
            if let Some(issue) =
                compatibility_issue(&manifest, &exemptions, &options.runtime_version)?
            {
                preflight.push(format!(
                    "Plugin {}@{} is incompatible with dsh {}: requirements {}",
                    issue.name,
                    issue.version,
                    issue.runtime_version,
                    serde_json::to_string(&issue.requirements).unwrap_or_else(|_| "{}".into())
                ));
                incompatible.push(issue);
            }
        }
    }
    if !preflight.is_empty() {
        let diagnostic = format!(
            "\ndsh: installation rejected: {}\ndsh: nothing was installed.\n",
            preflight.join("\n")
        );
        if let Ok(mut file) = log_file.lock() {
            let _ = file.write_all(diagnostic.as_bytes());
        }
        if let Some(callback) = &options.on_output {
            callback(&diagnostic, InstallLogStream::Stderr);
        }
        let mut result = PackageResult::new(
            1,
            diagnostic.clone(),
            diagnostic.len() > options.output_bytes,
            log_path.display().to_string(),
        );
        result.incompatible = (!incompatible.is_empty()).then_some(incompatible);
        return Ok(result);
    }

    let anchored: Vec<String> = args
        .iter()
        .map(|arg| anchor_path_spec(arg, &context.cwd))
        .collect();
    let (run, captured, stalled) = run_captured_process(
        &dir,
        &command_name(options),
        &options.args,
        &anchored,
        &environment,
        options,
        log_file.clone(),
    )
    .await?;
    let mut output = String::from_utf8_lossy(&captured.bytes).into_owned();
    let mut truncated = captured.truncated;
    let mut exit_code = run.exit_code;
    if let Some(error) = run.spawn_error {
        if output.is_empty() {
            output = error.clone();
            truncated = error.len() > options.output_bytes;
        }
    }
    if stalled {
        let notice = format!(
            "dsh: pnpm printed nothing for {}ms and was terminated\n",
            options.idle_timeout_ms.unwrap_or_default()
        );
        if let Ok(mut file) = log_file.lock() {
            let _ = file.write_all(notice.as_bytes());
        }
        if let Some(callback) = &options.on_output {
            callback(&notice, InstallLogStream::Stderr);
        }
        output.push_str(&notice);
    }

    let mut warnings = Vec::new();
    let mut unmet: Option<PackageUnmet> = None;
    if exit_code == 0 && !stalled {
        let after = read_profile_manifest("dsh", &dir)?;
        let mut seen = false;
        for (name, spec) in direct_dependencies(&after) {
            let package_dir = dir.join("node_modules").join(&name);
            let Ok(Some(installed)) = optional_file(&package_dir.join("package.json")) else {
                continue;
            };
            let untouched = before_dependencies.get(&name) == Some(&spec)
                && installed_before
                    .get(&name)
                    .is_some_and(|before| before.as_deref() == Some(installed.as_str()));
            let mut found = Vec::new();
            let mut issues = Vec::new();
            match read_profile_manifest("dsh", &package_dir) {
                Ok(manifest) => {
                    let installed_as =
                        format!("{}@{}", name, manifest.version.clone().unwrap_or_default());
                    if let Some(expected) = &options.expected {
                        let wanted = format!("{}@{}", expected.name, expected.version);
                        if name == expected.name {
                            seen = true;
                            if installed_as != wanted {
                                if unmet != Some(PackageUnmet::UnexpectedPackage) {
                                    unmet = Some(PackageUnmet::UnexpectedPackage);
                                }
                                found.push(format!(
                                    "{installed_as} is installed where {wanted} was expected"
                                ));
                            } else if manifest.bundle().is_none() {
                                if unmet != Some(PackageUnmet::UnexpectedPackage) {
                                    unmet = Some(PackageUnmet::NotBundle);
                                }
                                found.push(format!("{installed_as} declares no bundle"));
                            } else if let Err(error) = patch_files_validate(&package_dir, &manifest)
                            {
                                found.push(error);
                            }
                        } else if !untouched {
                            unmet = Some(PackageUnmet::UnexpectedPackage);
                            found.push(format!(
                                "{installed_as} is installed where {wanted} was expected"
                            ));
                        }
                    }
                    let mut candidates = vec![manifest_value(&manifest)];
                    candidates.extend(
                        bundle_component_manifests(
                            &manifest,
                            &package_dir,
                            &context.install_anchor,
                        )
                        .iter()
                        .map(manifest_value),
                    );
                    for candidate in candidates {
                        match compatibility_issue(
                            &candidate,
                            &read_profile_version_exemptions(&dir),
                            &options.runtime_version,
                        ) {
                            Ok(Some(issue)) => {
                                found.push(format!(
                                    "Plugin {}@{} is incompatible with dsh {}: requirements {}",
                                    issue.name,
                                    issue.version,
                                    issue.runtime_version,
                                    serde_json::to_string(&issue.requirements)
                                        .unwrap_or_else(|_| "{}".into())
                                ));
                                issues.push(issue);
                            }
                            Ok(None) => {}
                            Err(error) => found.push(error),
                        }
                    }
                }
                Err(error) => {
                    found.push(format!("Cannot validate installed package {name}: {error}"))
                }
            }
            if !found.is_empty() {
                if !untouched {
                    warnings.extend(found);
                    incompatible.extend(issues);
                } else {
                    let notice = format!(
                        "\ndsh: warning: {}\ndsh: it stays installed but profile startup denies it until you grant an exemption for those exact versions.\n",
                        found.join("\n")
                    );
                    if let Ok(mut file) = log_file.lock() {
                        let _ = file.write_all(notice.as_bytes());
                    }
                    if let Some(callback) = &options.on_output {
                        callback(&notice, InstallLogStream::Stderr);
                    }
                }
            }
        }
        if let Some(expected) = &options.expected {
            if !seen {
                unmet = Some(PackageUnmet::UnexpectedPackage);
                warnings.push(format!(
                    "{}@{} is not installed",
                    expected.name, expected.version
                ));
            }
        }
    }
    if !warnings.is_empty() {
        restore_files(&saved_files)?;
        let had_lockfile = saved_files
            .iter()
            .any(|(path, text)| path.ends_with("pnpm-lock.yaml") && text.is_some());
        let repair = vec![
            "install".to_owned(),
            if had_lockfile {
                "--frozen-lockfile".into()
            } else {
                "--config.lockfile=false".into()
            },
        ];
        let repair_output = execute_view(
            &dir,
            &command_name(options),
            &options.args,
            &environment,
            &repair,
            options.idle_timeout_ms.unwrap_or(LOOKUP_TIMEOUT_MS),
        )
        .await;
        let restoration = if repair_output
            .map(|output| output.status.success())
            .unwrap_or(false)
        {
            "restored package.json, pnpm-lock.yaml, and node_modules"
        } else {
            "restored package.json and pnpm-lock.yaml, but node_modules could not be reinstalled; run 'dsh plugin install'"
        };
        let diagnostic = format!(
            "\ndsh: installation rejected: {}\ndsh: {}.\n",
            warnings.join("\n"),
            restoration
        );
        if let Ok(mut file) = log_file.lock() {
            let _ = file.write_all(diagnostic.as_bytes());
        }
        if let Some(callback) = &options.on_output {
            callback(&diagnostic, InstallLogStream::Stderr);
        }
        output.push_str(&diagnostic);
        exit_code = 1;
    } else if exit_code == 0 && !stalled && options.activate_new_bundles != Some(false) {
        let unsupported =
            reconcile_activation(&before, &dir, &context.install_anchor, options).await?;
        if !unsupported.is_empty() {
            let diagnostic = format!(
                "\ndsh: bundle activation rejected: {}\ndsh: installed dependencies remain; bundle selection is unchanged. Use a supported Host or remove the unwanted dependencies with 'dsh plugin remove <package>'.\n",
                unsupported.join("\n")
            );
            if let Ok(mut file) = log_file.lock() {
                let _ = file.write_all(diagnostic.as_bytes());
            }
            if let Some(callback) = &options.on_output {
                callback(&diagnostic, InstallLogStream::Stderr);
            }
            output.push_str(&diagnostic);
            exit_code = 1;
        }
    }
    if exit_code != 0 || stalled {
        // pnpm has exited by now. The caller must never inherit a half-written
        // dependency manifest or lockfile; downloaded module files may remain.
        let _ = restore_files(&saved_files);
    }
    let _ = tokio::fs::remove_file(run_record_path(&dir)).await;
    let mut result =
        PackageResult::new(exit_code, output, truncated, log_path.display().to_string());
    result.timed_out = stalled.then_some(true);
    if exit_code != 0 || stalled {
        result.kind = Some(classify_install_failure(&InstallFailureFacts {
            log: result.output.clone(),
            spawn_enoent: run.spawn_enoent,
            timed_out: stalled,
        }));
    }
    result.incompatible = (!incompatible.is_empty()).then_some(incompatible);
    result.unmet = unmet;
    Ok(result)
}

/// Initialize and run the dsh plugin command with the same write lock as the service.
pub async fn run_plugin_command(
    context: &PackageOperationContext,
    args: &[String],
    options: &PackageOperationOptions,
) -> Result<PackageResult, String> {
    let dir = context.profile_dir()?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let lock_path = dir.join("package.json");
    let wait = options.lock_wait_ms;
    with_file_lock(
        lock_path,
        || async {
            if !dir.join("package.json").exists() {
                init_profile(&dir, &context.profile, &[]).map_err(|e| e.to_string())?;
                if let Some(callback) = &options.on_output {
                    callback(
                        &format!(
                            "dsh: initialized profile {} at {}\n",
                            context.profile,
                            dir.display()
                        ),
                        InstallLogStream::Stderr,
                    );
                }
            }
            run_profile_pnpm(context, args, options).await
        },
        FileLockOptions { wait_ms: wait },
    )
    .await
    .map_err(|error| error.to_string())
}

/// What one registry lookup answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageViewResult {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub cause: Option<String>,
}

/// Bounds of one registry lookup.
pub struct PackageViewOptions {
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cancellation: Option<OperationCancellation>,
    pub timeout_ms: u64,
    pub registry: Option<RegistryValue>,
    pub fields: Vec<String>,
}

/// The argument that sends one pnpm command to a registry.
pub fn registry_arguments(registry: &RegistryValue) -> Vec<String> {
    registry
        .as_ref()
        .map(|registry| format!("--registry={registry}"))
        .into_iter()
        .collect()
}

fn scrubbed_environment(extra: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (key, value) in std::env::vars() {
        if is_bootstrap_only(&key) {
            env.insert(key, value);
        }
    }
    env.extend(extra.clone());
    env
}

/// Read the registry pnpm's own configuration names in the profile.
pub async fn read_profile_registry(
    dir: &Path,
    command: Option<&str>,
    args: &[String],
    env: &BTreeMap<String, String>,
    timeout_ms: u64,
) -> Result<Option<String>, String> {
    let environment = scrubbed_environment(env);
    let arguments = vec!["config".into(), "get".into(), "registry".into()];
    let output = execute_view(
        dir,
        command.unwrap_or("pnpm"),
        args,
        &environment,
        &arguments,
        timeout_ms,
    )
    .await
    .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Ok(None);
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let answer = stdout.trim().split('\n').next_back().unwrap_or("").trim();
    Ok(
        (answer.starts_with("http://") || answer.starts_with("https://"))
            .then(|| answer.to_owned()),
    )
}

/// Ask the registry what a spec names through `pnpm view`.
pub async fn view_profile_package(
    dir: &Path,
    spec: &str,
    options: &PackageViewOptions,
) -> Result<PackageViewResult, String> {
    let registry = options.registry.clone().flatten();
    let mut arguments = vec!["view".into(), spec.into()];
    arguments.extend(options.fields.iter().cloned());
    arguments.push("--json".into());
    arguments.extend(registry_arguments(&registry));
    arguments.push("--config.fetch-retries=0".into());
    let environment = scrubbed_environment(&options.env);
    let output = execute_view(
        dir,
        options.command.as_deref().unwrap_or("pnpm"),
        &options.args,
        &environment,
        &arguments,
        options.timeout_ms,
    )
    .await;
    let cancelled = options
        .cancellation
        .as_ref()
        .is_some_and(OperationCancellation::is_cancelled);
    match output {
        Ok(output) => Ok(PackageViewResult {
            exit_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            timed_out: false,
            cause: None,
        }),
        Err(error) if error.kind() == std::io::ErrorKind::TimedOut || cancelled => {
            Ok(PackageViewResult {
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: true,
                cause: None,
            })
        }
        Err(error) => Ok(PackageViewResult {
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: false,
            cause: Some(error.to_string()),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_only_relative_path_specs() {
        assert_eq!(anchor_path_spec("../x", Path::new("/a/b")), "/a/x");
    }

    #[test]
    fn direct_dependencies_merge_fields_in_order() {
        let manifest: ProfileManifest = serde_json::from_value(serde_json::json!({
            "dependencies":{"a":"1"},"optionalDependencies":{"b":"2"},"devDependencies":{"c":"3"}
        }))
        .unwrap();
        let deps = direct_dependencies(&manifest);
        assert_eq!(deps.keys().cloned().collect::<Vec<_>>(), ["a", "b", "c"]);
    }
}
