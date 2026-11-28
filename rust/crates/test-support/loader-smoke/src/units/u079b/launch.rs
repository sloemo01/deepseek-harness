//! Subprocess harness for keyless example smokes that boot a real `cordis.yml`
//! through an app bin, ported from `packages/test-support/loader-smoke/src/index.ts`.
//!
//! The harness resolves a mode-aware launch: booting an example bin from TypeScript
//! source under `tsx` (the zero-build dev path) or from built `lib/` under plain
//! Node. Because the Rust harness is not itself a Node process, the two Node-runtime
//! inputs the original reads implicitly are resolved externally: the child executable
//! is the `node` binary found on `PATH` (the original uses `process.execPath`), and
//! the tsx hook path the original obtains from `import.meta.resolve` is resolved by
//! asking that Node binary, evaluating the same resolution in ESM eval scope.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dsh_prelude::serde_json;
use dsh_prelude::tokio::io::AsyncReadExt;
use dsh_prelude::tokio::process::Command;

/// Process deadline the subprocess owns before the harness reports a hang.
pub const DEFAULT_PROCESS_TIMEOUT_MS: u64 = 30_000;

/// Vitest deadline that leaves room for the subprocess-owned 30-second diagnostic timeout.
pub const LOADER_SMOKE_TEST_TIMEOUT_MS: u64 = DEFAULT_PROCESS_TIMEOUT_MS + 15_000;

/// Environment variable selecting the mode; CI sets it to `lib`, dev leaves it unset (`src`).
pub const EXAMPLE_MODE_ENV: &str = "DSH_EXAMPLE_MODE";

/// Every environment name that carries proxy configuration; cleared in spawned children so a
/// fixture-server request never reaches a proxy that cannot resolve the fixture host.
/// Mirrors `PROXY_ENV_NAMES` from `@deepseek-ai/dsh-http-proxy`.
pub const PROXY_ENV_NAMES: &[&str] = &[
    "http_proxy",
    "HTTP_PROXY",
    "https_proxy",
    "HTTPS_PROXY",
    "no_proxy",
    "NO_PROXY",
    "all_proxy",
    "ALL_PROXY",
];

/// One environment overlay entry: `None` removes the name from the child rather than
/// setting it empty, matching the `undefined` spawn contract of the original.
pub type EnvOverlay = BTreeMap<String, Option<String>>;

/// Failure surface of the launch resolver and the subprocess harness. Messages match the
/// TypeScript originals verbatim because smokes pin them in diagnostics.
#[derive(Debug)]
pub struct LoaderSmokeError(pub String);

impl std::fmt::Display for LoaderSmokeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoaderSmokeError {}

fn error(message: impl Into<String>) -> LoaderSmokeError {
    LoaderSmokeError(message.into())
}

/// Format one number the way JavaScript's `String(number)` / template interpolation does:
/// integral values carry no fraction.
fn js_number(value: f64) -> String {
    if value.fract() == 0.0 && value.is_finite() {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// Encode one string the way `JSON.stringify` does for the simple cases the original
/// interpolates (control characters, quotes, and backslashes escaped).
fn js_json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
}

/// Which artifact an example bin is booted from: unbuilt `src` via tsx, or built `lib` via plain Node.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExampleMode {
    Src,
    Lib,
}

/// Parse an [`ExampleMode`] from a raw string, defaulting to `src` when absent so an unset
/// environment reproduces the dev/tsx behavior. Errors on any other value rather than silently
/// falling back, so a typo in a gate's env fails loud.
pub fn resolve_example_mode(raw: Option<&str>) -> Result<ExampleMode, LoaderSmokeError> {
    match raw {
        None | Some("") | Some("src") => Ok(ExampleMode::Src),
        Some("lib") => Ok(ExampleMode::Lib),
        Some(other) => Err(error(format!(
            "{EXAMPLE_MODE_ENV} must be 'src' or 'lib', got {}.",
            js_json_string(other)
        ))),
    }
}

/// Resolve the mode from the process environment, the default input of the original.
pub fn resolve_example_mode_from_env() -> Result<ExampleMode, LoaderSmokeError> {
    resolve_example_mode(std::env::var(EXAMPLE_MODE_ENV).ok().as_deref())
}

/// The environment overlay that removes every proxy name from a spawned child.
pub fn cleared_proxy_env() -> EnvOverlay {
    PROXY_ENV_NAMES
        .iter()
        .map(|name| ((*name).to_owned(), None))
        .collect()
}

/// Inputs to [`resolve_example_launch`].
#[derive(Clone, Debug, Default)]
pub struct ExampleLaunchOptions {
    /// Absolute path to the example bin's TypeScript source entry (`<pkg>/src/bin.ts`); the `lib` bin is derived from it.
    pub src_bin: String,
    /// Explicit plain-Node entry for `lib` mode; test fixtures may point this at Node-type-strippable TypeScript.
    pub lib_bin: Option<String>,
    /// Arguments passed after the bin — the config, positional or flagged.
    pub config_args: Option<Vec<String>>,
    /// The mode to launch in; defaults to the environment's mode.
    pub mode: Option<ExampleMode>,
    /// Absolute repo tsconfig whose `paths` map resolves unbuilt workspace imports. Required in `src` mode, ignored in `lib`.
    pub tsconfig_path: Option<String>,
    /// Select the ESM-only tsx hook instead of the generic loader.
    pub source_import: Option<SourceImport>,
    /// Extra environment entries the mode-specific ones layer over.
    pub env: Option<EnvOverlay>,
    /// Pre-resolved tsx hook argument. When absent, `src` mode asks the Node binary to
    /// perform the same resolution `import.meta.resolve` performs in the original.
    pub tsx_import: Option<String>,
}

/// Source-hook selection; see `ExampleLaunchOptions::source_import`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceImport {
    TsxEsm,
}

impl SourceImport {
    fn specifier(self) -> &'static str {
        match self {
            Self::TsxEsm => "tsx/esm",
        }
    }
}

/// The resolved spawn: spawn `command` with `args`, the parent environment overlaid by `env`.
#[derive(Clone, Debug)]
pub struct ExampleLaunch {
    /// The executable to spawn — the Node binary.
    pub command: String,
    /// Node flags, the resolved bin, then the caller's `config_args`.
    pub args: Vec<String>,
    /// Mode-specific environment (`TSX_TSCONFIG_PATH` in `src`) layered over the caller's entries.
    pub env: EnvOverlay,
}

/// Derive the built-lib bin (`<pkg>/lib/<name>.js`) from a source bin (`<pkg>/src/<name>.ts`).
pub fn to_lib_bin(src_bin: &str) -> Result<String, LoaderSmokeError> {
    const MARKER_LENGTH: usize = "/src/".len();
    let forward = src_bin.rfind("/src/");
    let backward = src_bin.rfind("\\src\\");
    let cut = match (forward, backward) {
        (Some(f), Some(b)) => Some(f.max(b)),
        (Some(f), None) => Some(f),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    let Some(cut) = cut else {
        return Err(error(format!(
            "resolveExampleLaunch: expected a \"/src/\" segment or Windows equivalent in bin path {}.",
            js_json_string(src_bin)
        )));
    };
    let separator = &src_bin[cut..cut + 1];
    let tail = &src_bin[cut + MARKER_LENGTH..];
    let tail = tail
        .strip_suffix(".ts")
        .map_or_else(|| tail.to_owned(), |stem| format!("{stem}.js"));
    Ok(format!(
        "{}{separator}lib{separator}{tail}",
        &src_bin[..cut],
    ))
}

/// Resolve the tsx hook argument the way `import.meta.resolve(specifier)` does inside the
/// TypeScript harness: ask the Node binary to perform ESM resolution of the specifier.
fn resolve_tsx_import_with_node(node: &str, specifier: &str) -> Result<String, LoaderSmokeError> {
    let script = format!(
        "process.stdout.write(import.meta.resolve({}))",
        js_json_string(specifier)
    );
    let output = std::process::Command::new(node)
        .arg("--input-type=module")
        .arg("--eval")
        .arg(script)
        .output()
        .map_err(|e| {
            error(format!(
                "resolveExampleLaunch: failed to resolve {specifier} through node: {e}"
            ))
        })?;
    if !output.status.success() {
        return Err(error(format!(
            "resolveExampleLaunch: failed to resolve {specifier} through node: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    String::from_utf8(output.stdout).map_err(|e| {
        error(format!(
            "resolveExampleLaunch: node resolution of {specifier} was not utf-8: {e}"
        ))
    })
}

/// The Node executable spawned children run under. The original uses `process.execPath`
/// because the harness itself is a Node process; the Rust port resolves `node` on `PATH`.
pub fn node_executable() -> String {
    "node".to_owned()
}

/// Resolve how to spawn an example bin in the selected mode.
///
/// `src` yields `node --import <tsx> <srcBin> <configArgs>` with `TSX_TSCONFIG_PATH` set so the
/// tsconfig `paths` map resolves workspace imports to source. `lib` yields
/// `node <libBin> <configArgs>` under plain Node with no tsx and no paths map.
pub fn resolve_example_launch(
    options: &ExampleLaunchOptions,
) -> Result<ExampleLaunch, LoaderSmokeError> {
    let mode = match options.mode {
        Some(mode) => mode,
        None => resolve_example_mode_from_env()?,
    };
    let config_args = options.config_args.clone().unwrap_or_default();
    // A smoke launches a real `dsh` against local fixtures, so it must not inherit the machine's
    // network policy: `None` entries remove the proxy names from the child rather than setting
    // them empty.
    let mut env = cleared_proxy_env();
    if let Some(overlay) = &options.env {
        for (key, value) in overlay {
            env.insert(key.clone(), value.clone());
        }
    }

    if mode == ExampleMode::Src {
        let Some(tsconfig_path) = &options.tsconfig_path else {
            return Err(error(
                "resolveExampleLaunch: 'src' mode needs tsconfigPath for the workspace paths map.",
            ));
        };
        let tsx_loader = match &options.tsx_import {
            Some(resolved) => resolved.clone(),
            None => {
                let specifier = options.source_import.map_or("tsx", SourceImport::specifier);
                resolve_tsx_import_with_node(&node_executable(), specifier)?
            }
        };
        env.insert("TSX_TSCONFIG_PATH".to_owned(), Some(tsconfig_path.clone()));
        return Ok(ExampleLaunch {
            command: node_executable(),
            args: {
                let mut args = vec!["--import".to_owned(), tsx_loader, options.src_bin.clone()];
                args.extend(config_args);
                args
            },
            env,
        });
    }

    let bin = match &options.lib_bin {
        Some(lib_bin) => lib_bin.clone(),
        None => to_lib_bin(&options.src_bin)?,
    };
    let mut args = vec![bin];
    args.extend(config_args);
    Ok(ExampleLaunch {
        command: node_executable(),
        args,
        env,
    })
}

/// How the subprocess working directory is chosen. The cwd is either one the harness expands
/// from a prefix and owns, or a caller-provided directory it reuses and leaves in place; the two
/// cannot be combined.
#[derive(Clone, Debug)]
pub enum LoaderSmokeCwd {
    /// Prefix for the isolated temporary process cwd, with an optional parent defaulting
    /// to the platform temporary directory.
    Temp {
        prefix: String,
        parent: Option<PathBuf>,
    },
    /// Existing directory to use as the process cwd; the caller owns its cleanup.
    Provided(PathBuf),
}

/// Boxed future returned by the world-state hooks.
pub type HookFuture =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), LoaderSmokeError>> + Send>>;
/// World-state hook run in the isolated cwd.
pub type SmokeHook = Box<dyn FnOnce(&Path) -> HookFuture + Send>;

/// Inputs every real-Loader example smoke supplies.
pub struct LoaderSmokeOptions {
    /// Human-readable example name used in failure diagnostics.
    pub label: String,
    /// Absolute app-bin source path (`<pkg>/src/bin.ts`); the `lib` bin is derived from it.
    pub bin_script: String,
    /// Explicit plain-Node entry for `lib` mode; intended for test fixtures outside a package `src/` tree.
    pub lib_bin_script: Option<String>,
    /// Absolute real Loader config path, passed as the sole bin argument by default.
    pub config_path: String,
    /// Complete argv after the bin path; overrides the default `[configPath]`.
    pub bin_args: Option<Vec<String>>,
    /// Absolute repo tsconfig path used for unbuilt workspace-package resolution (required in `src` mode).
    pub tsconfig_path: String,
    /// Boot from source via tsx (`src`) or built lib via plain Node (`lib`); defaults to the environment's mode.
    pub mode: Option<ExampleMode>,
    /// Source hook selection; see `ExampleLaunchOptions::source_import`.
    pub source_import: Option<SourceImport>,
    /// Environment overrides layered over the parent and isolated DSH homes.
    pub env: Option<EnvOverlay>,
    /// Process deadline override for harness tests.
    pub process_timeout_ms: Option<u64>,
    /// Optional world-state setup run in the isolated cwd before process start.
    pub prepare: Option<SmokeHook>,
    /// Optional world-state assertion run in the isolated cwd before cleanup.
    pub inspect: Option<SmokeHook>,
    /// Exact process exit code this smoke expects; defaults to `0`.
    pub expected_exit_code: Option<i32>,
    /// The working-directory choice.
    pub cwd: LoaderSmokeCwd,
    /// Pre-resolved tsx hook argument forwarded to [`resolve_example_launch`].
    pub tsx_import: Option<String>,
}

/// Captured output from a Loader smoke that exited successfully.
#[derive(Clone, Debug)]
pub struct LoaderSmokeResult {
    /// Complete stdout after clean exit.
    pub stdout: String,
    /// Complete stderr after clean exit.
    pub stderr: String,
}

struct CapturedOutput {
    stdout: String,
    stderr: String,
    exit_code: Option<i32>,
    timed_out: bool,
}

/// Spawn the child with stdin closed immediately (the fixture-visible stdin-close contract),
/// collect both streams to completion, and kill with SIGKILL once the deadline passes.
async fn spawn_and_collect(
    launch: &ExampleLaunch,
    cwd: &Path,
    process_timeout_ms: u64,
) -> Result<CapturedOutput, LoaderSmokeError> {
    let mut command = Command::new(&launch.command);
    command
        .args(&launch.args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for (key, value) in &launch.env {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
    let mut child = command
        .spawn()
        .map_err(|e| error(format!("failed to spawn {}: {e}", launch.command)))?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_task = dsh_prelude::tokio::spawn(async move {
        let mut buffer = Vec::new();
        if let Some(pipe) = stdout_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buffer).await;
        }
        buffer
    });
    let stderr_task = dsh_prelude::tokio::spawn(async move {
        let mut buffer = Vec::new();
        if let Some(pipe) = stderr_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buffer).await;
        }
        buffer
    });

    let deadline = std::time::Duration::from_millis(process_timeout_ms);
    // The wait future is owned by the timeout, so an expired deadline drops it and releases
    // the child for the SIGKILL that mirrors execa's `killSignal: 'SIGKILL'` timeout.
    let (timed_out, exit_code) =
        match dsh_prelude::tokio::time::timeout(deadline, child.wait()).await {
            Ok(Ok(status)) => (false, status.code()),
            Ok(Err(e)) => return Err(error(format!("failed to await {}: {e}", launch.command))),
            Err(_) => {
                let _ = child.kill().await;
                (true, None)
            }
        };
    let stdout = stdout_task.await.unwrap_or_default();
    let stderr = stderr_task.await.unwrap_or_default();
    Ok(CapturedOutput {
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        exit_code,
        timed_out,
    })
}

/// Boot one real Loader tree from an isolated cwd, close stdin immediately, and await a clean
/// exit. The helper owns process kill on every outcome and removes the temporary directory it
/// created; a caller-provided cwd is left in place so consecutive smokes can share one world.
pub async fn run_loader_smoke(
    mut options: LoaderSmokeOptions,
) -> Result<LoaderSmokeResult, LoaderSmokeError> {
    let provided_cwd = matches!(options.cwd, LoaderSmokeCwd::Provided(_));
    let (cwd, owned_dir) = match &options.cwd {
        LoaderSmokeCwd::Provided(path) => (path.clone(), None),
        LoaderSmokeCwd::Temp { prefix, parent } => {
            let parent = parent.clone().unwrap_or_else(std::env::temp_dir);
            let dir = tempfile::Builder::new()
                .prefix(prefix)
                .tempdir_in(parent)
                .map_err(|e| error(format!("failed to create temporary cwd: {e}")))?;
            let path = dir.path().to_path_buf();
            (path, Some(dir))
        }
    };
    let process_timeout_ms = options
        .process_timeout_ms
        .unwrap_or(DEFAULT_PROCESS_TIMEOUT_MS);

    let outcome = run_loader_smoke_inner(&mut options, &cwd, process_timeout_ms).await;

    if !provided_cwd {
        if let Some(dir) = owned_dir {
            let _ = dir.close();
        } else {
            let _ = std::fs::remove_dir_all(&cwd);
        }
    }
    outcome
}

async fn run_loader_smoke_inner(
    options: &mut LoaderSmokeOptions,
    cwd: &Path,
    process_timeout_ms: u64,
) -> Result<LoaderSmokeResult, LoaderSmokeError> {
    if let Some(prepare) = options.prepare.take() {
        prepare(cwd).await?;
    }
    let mut env: EnvOverlay = BTreeMap::new();
    env.insert(
        "DSH_HOME".to_owned(),
        Some(cwd.join(".dsh").to_string_lossy().into_owned()),
    );
    env.insert(
        "DSH_AGENTS_HOME".to_owned(),
        Some(cwd.join(".agents").to_string_lossy().into_owned()),
    );
    if let Some(overlay) = &options.env {
        for (key, value) in overlay {
            env.insert(key.clone(), value.clone());
        }
    }
    let launch = resolve_example_launch(&ExampleLaunchOptions {
        src_bin: options.bin_script.clone(),
        lib_bin: options.lib_bin_script.clone(),
        config_args: Some(
            options
                .bin_args
                .clone()
                .unwrap_or_else(|| vec![options.config_path.clone()]),
        ),
        mode: options.mode,
        tsconfig_path: Some(options.tsconfig_path.clone()),
        source_import: options.source_import,
        env: Some(env),
        tsx_import: options.tsx_import.clone(),
    })?;

    let result = spawn_and_collect(&launch, cwd, process_timeout_ms).await?;
    if result.timed_out {
        return Err(error(format!(
            "{} did not exit within {}s. stdout:\n{}\nstderr:\n{}",
            options.label,
            js_number(process_timeout_ms as f64 / 1_000.0),
            result.stdout,
            result.stderr
        )));
    }
    let expected_exit_code = options.expected_exit_code.unwrap_or(0);
    if result.exit_code != Some(expected_exit_code) {
        let actual = result
            .exit_code
            .map_or_else(|| "undefined".to_owned(), |code| format!("{code}"));
        return Err(error(format!(
            "{} exited {} (expected {}). stdout:\n{}\nstderr:\n{}",
            options.label,
            actual,
            js_number(f64::from(expected_exit_code)),
            result.stdout,
            result.stderr
        )));
    }
    if let Some(inspect) = options.inspect.take() {
        inspect(cwd).await?;
    }
    Ok(LoaderSmokeResult {
        stdout: result.stdout,
        stderr: result.stderr,
    })
}
