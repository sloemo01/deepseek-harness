//! Resolve the public SDK launch configuration to one dsh subprocess.
//!
//! The oracle resolves Node module URLs (`import.meta.resolve`); the Rust
//! port takes the already-resolved manifest filesystem paths explicitly,
//! which is the only semantic adaptation. Version checks, bin resolution,
//! source-launch fallback, argv construction, environment layering, and all
//! error text are exact.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use dsh_prelude::serde_json::Value;

use super::types::{HarnessClientOptions, SdkClientError};

/// Default bound for a profile to answer the SDK initialize handshake.
pub const DEFAULT_INITIALIZE_TIMEOUT_MS: u64 = 10_000;

/// Internal generic process launch used by the transport and fake-runtime tests.
pub struct RuntimeProcessOptions {
    /// Executable of the runtime host (the oracle uses `process.execPath`).
    pub command: PathBuf,
    /// Complete argv after the executable.
    pub args: Vec<String>,
    /// Working directory of the child, when overridden.
    pub cwd: Option<PathBuf>,
    /// Materialize the complete child environment when the client starts its
    /// subprocess.
    pub environment: Arc<dyn Fn() -> HashMap<String, String> + Send + Sync>,
    /// Human description used in timeout and transport diagnostics.
    pub description: String,
    /// Bound (ms) on the initial profile handshake.
    pub initialize_timeout_ms: u64,
    /// Per-request timeout (ms) when bounded.
    pub request_timeout_ms: Option<u64>,
    /// Bound (ms) on the `shutdown` exchange inside `close()`.
    pub shutdown_timeout_ms: Option<u64>,
    /// Grace (ms) for the runtime's stdin-EOF quiesce.
    pub dispose_eof_grace_ms: Option<u64>,
    /// Termination confirmation window (ms) after SIGTERM/SIGKILL.
    pub dispose_grace_ms: Option<u64>,
}

impl std::fmt::Debug for RuntimeProcessOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeProcessOptions")
            .field("command", &self.command)
            .field("args", &self.args)
            .field("cwd", &self.cwd)
            .field("description", &self.description)
            .field("initialize_timeout_ms", &self.initialize_timeout_ms)
            .field("request_timeout_ms", &self.request_timeout_ms)
            .field("shutdown_timeout_ms", &self.shutdown_timeout_ms)
            .field("dispose_eof_grace_ms", &self.dispose_eof_grace_ms)
            .field("dispose_grace_ms", &self.dispose_grace_ms)
            .finish_non_exhaustive()
    }
}

/// Node argv plus internal profile patches required by one resolved dsh entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DshNodeLaunch {
    /// Arguments before the profile selector.
    pub node_args: Vec<String>,
    /// Internal patches applied below caller-supplied patches.
    pub patches: Vec<String>,
    /// Environment values required by the resolved entry mode.
    pub environment: HashMap<String, String>,
}

/// Lexically resolve `path` against `base`, mirroring Node's `path.resolve`:
/// absolute inputs win, `.`/`..` segments normalize without touching the
/// filesystem.
pub fn lexical_resolve(base: &Path, path: &Path) -> PathBuf {
    let mut components: Vec<Component<'_>> = Vec::new();
    let input = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    };
    for component in input.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(components.last(), Some(Component::Normal(_))) {
                    components.pop();
                } else if !matches!(components.first(), Some(Component::RootDir)) {
                    components.push(component);
                }
            }
            other => components.push(other),
        }
    }
    let mut result = PathBuf::new();
    for component in components {
        result.push(component.as_os_str());
    }
    if result.as_os_str().is_empty() {
        result.push(".");
    }
    result
}

/// Read one package manifest's version and bin fields.
fn manifest(path: &Path) -> Result<Value, SdkClientError> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        SdkClientError::Launch(format!(
            "failed to read package manifest {}: {error}",
            path.display()
        ))
    })?;
    dsh_prelude::serde_json::from_str(&text).map_err(|error| {
        SdkClientError::Launch(format!(
            "failed to parse package manifest {}: {error}",
            path.display()
        ))
    })
}

fn manifest_version(value: &Value) -> Option<&str> {
    value.get("version").and_then(Value::as_str)
}

/// JavaScript `String(value)` rendering for the version diagnostic.
fn js_string(version: Option<&str>) -> String {
    match version {
        Some(version) => version.to_owned(),
        None => "undefined".to_owned(),
    }
}

/// Resolve and version-check a dsh executable from package manifests.
///
/// `dsh_manifest` / `client_manifest` are the resolved filesystem paths of
/// the two `package.json` files (the oracle passes `file:` URLs; the paths
/// are their exact equivalent).
pub fn resolve_dsh_bin_from_manifests(
    dsh_manifest: &Path,
    client_manifest: &Path,
) -> Result<PathBuf, SdkClientError> {
    let dsh_manifest_value = manifest(dsh_manifest)?;
    let client_manifest_value = manifest(client_manifest)?;
    let dsh_version = manifest_version(&dsh_manifest_value);
    let client_version = manifest_version(&client_manifest_value);
    if dsh_version.is_none() || dsh_version != client_version {
        return Err(SdkClientError::Launch(format!(
            "dsh SDK client {} requires the same dsh version, got {}",
            js_string(client_version),
            js_string(dsh_version),
        )));
    }
    let bin = match dsh_manifest_value.get("bin") {
        Some(Value::Object(object)) => object.get("dsh").and_then(Value::as_str).map(str::to_owned),
        Some(Value::String(bin)) => Some(bin.clone()),
        _ => None,
    };
    let bin = match bin {
        Some(bin) if !bin.is_empty() => bin,
        _ => {
            return Err(SdkClientError::Launch(
                "@deepseek-ai/dsh declares no dsh executable".to_owned(),
            ));
        }
    };
    let package_dir = dsh_manifest.parent().unwrap_or_else(|| Path::new("."));
    Ok(lexical_resolve(package_dir, Path::new(&bin)))
}

/// Resolve the Node launch for one same-version dsh package: the built output
/// when present, or the source entry plus its compatibility patch and tsx
/// environment. `source_loader` is the absolute tsx loader URL/path; when
/// `None` the bare `tsx/esm` specifier is used (the Rust port has no
/// `import.meta.resolve`; integrators resolving against a real Node
/// installation pass the resolved loader explicitly).
pub fn resolve_dsh_node_launch_from_manifests(
    dsh_manifest: &Path,
    client_manifest: &Path,
    source_loader: Option<&str>,
) -> Result<DshNodeLaunch, SdkClientError> {
    let bin = resolve_dsh_bin_from_manifests(dsh_manifest, client_manifest)?;
    if bin.exists() {
        return Ok(DshNodeLaunch {
            node_args: vec![bin.to_string_lossy().into_owned()],
            patches: Vec::new(),
            environment: HashMap::new(),
        });
    }
    let package_dir = dsh_manifest.parent().unwrap_or_else(|| Path::new("."));
    let source_bin = package_dir.join("src/bin.ts");
    let source_patch = package_dir.join("src/sdk-source.cordis.patch.yml");
    let source_tsconfig = package_dir.join("tsconfig.json");
    if !source_bin.exists() || !source_patch.exists() || !source_tsconfig.exists() {
        return Err(SdkClientError::Launch(format!(
            "@deepseek-ai/dsh is missing its built executable {} and complete source launch files {}, {}, {}",
            bin.display(),
            source_bin.display(),
            source_patch.display(),
            source_tsconfig.display(),
        )));
    }
    let loader = source_loader.unwrap_or("tsx/esm");
    let mut environment = HashMap::new();
    environment.insert(
        "TSX_TSCONFIG_PATH".to_owned(),
        source_tsconfig.to_string_lossy().into_owned(),
    );
    Ok(DshNodeLaunch {
        node_args: vec![
            "--import".to_owned(),
            loader.to_owned(),
            source_bin.to_string_lossy().into_owned(),
        ],
        patches: vec![source_patch.to_string_lossy().into_owned()],
        environment,
    })
}

/// The host-side resolution products `resolveDshLaunch` needs when the caller
/// does not pin `dshBin`: the runtime executable (the oracle uses
/// `process.execPath`) plus the installed dsh node launch. Supplying these
/// explicitly is the Rust port's injection seam for a native dsh binary.
pub struct DshLaunchResolution {
    /// Executable spawned as the runtime host.
    pub runtime_executable: PathBuf,
    /// Argv/patch/environment products of the installed dsh resolution.
    pub node_launch: DshNodeLaunch,
}

/// Resolve caller-relative filesystem inputs and construct canonical dsh argv.
///
/// `resolution` supplies the runtime executable and is required when
/// `options.dsh_bin` is `None` — mirroring the oracle's installed-package
/// resolution failing when no same-version dsh is resolvable.
pub fn resolve_dsh_launch(
    options: &HarnessClientOptions,
    caller_cwd: &Path,
    resolution: Option<&DshLaunchResolution>,
) -> Result<RuntimeProcessOptions, SdkClientError> {
    let profile = options.profile.clone().unwrap_or_else(|| "sdk".to_owned());
    let (runtime_executable, node_launch) = match &options.dsh_bin {
        Some(dsh_bin) => (
            resolution.map(|value| value.runtime_executable.clone()),
            DshNodeLaunch {
                node_args: vec![
                    lexical_resolve(caller_cwd, dsh_bin)
                        .to_string_lossy()
                        .into_owned(),
                ],
                patches: Vec::new(),
                environment: HashMap::new(),
            },
        ),
        None => match resolution {
            Some(resolution) => (
                Some(resolution.runtime_executable.clone()),
                resolution.node_launch.clone(),
            ),
            None => {
                return Err(SdkClientError::Launch(
                    "no dsh launch resolution available: pass dshBin or a DshLaunchResolution"
                        .to_owned(),
                ));
            }
        },
    };
    let patches: Vec<String> = node_launch
        .patches
        .iter()
        .cloned()
        .chain(options.patches.iter().map(|path| {
            lexical_resolve(caller_cwd, path)
                .to_string_lossy()
                .into_owned()
        }))
        .collect();
    let dsh_home = options.dsh_home.as_ref().map(|home| {
        lexical_resolve(caller_cwd, home)
            .to_string_lossy()
            .into_owned()
    });
    // Direct-executable fallback (no runtime host resolution): the bin itself
    // is spawned, so it must not also lead the argument vector.
    let skip_bin_arg = options.dsh_bin.is_some() && resolution.is_none();
    let mut args: Vec<String> = node_launch
        .node_args
        .iter()
        .skip(if skip_bin_arg { 1 } else { 0 })
        .cloned()
        .collect();
    args.push("--profile".to_owned());
    args.push(profile.clone());
    for patch in &patches {
        args.push("--patch".to_owned());
        args.push(patch.clone());
    }
    // The environment is materialized at spawn time: a caller-supplied env
    // replaces the parent environment entirely; otherwise the parent env is
    // read when the closure runs. Launch env and DSH_HOME layer above both.
    let caller_env = options.env.clone();
    let launch_environment = node_launch.environment.clone();
    let environment = Arc::new(move || {
        let mut env = match &caller_env {
            Some(env) => env.clone(),
            None => std::env::vars().collect(),
        };
        for (key, value) in &launch_environment {
            env.insert(key.clone(), value.clone());
        }
        if let Some(home) = &dsh_home {
            env.insert("DSH_HOME".to_owned(), home.clone());
        }
        env
    });
    let command = match (&options.dsh_bin, runtime_executable) {
        // With an explicit dshBin the oracle still spawns the runtime
        // executable with the bin as its first argument; without a supplied
        // resolution the bin itself is the best available host evidence.
        (Some(dsh_bin), None) => lexical_resolve(caller_cwd, dsh_bin),
        (_, Some(executable)) => executable,
        (None, None) => unreachable!("resolution presence checked above"),
    };
    Ok(RuntimeProcessOptions {
        command,
        args,
        cwd: options
            .process_cwd
            .as_ref()
            .map(|cwd| lexical_resolve(caller_cwd, cwd)),
        environment,
        description: format!(
            "dsh profile {}",
            dsh_prelude::serde_json::to_string(&profile)
                .unwrap_or_else(|_| format!("\"{profile}\""))
        ),
        initialize_timeout_ms: options
            .initialize_timeout_ms
            .unwrap_or(DEFAULT_INITIALIZE_TIMEOUT_MS),
        request_timeout_ms: options.request_timeout_ms,
        shutdown_timeout_ms: options.shutdown_timeout_ms,
        dispose_eof_grace_ms: options.dispose_eof_grace_ms,
        dispose_grace_ms: options.dispose_grace_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_manifest(dir: &Path, name: &str, content: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, content).expect("write manifest");
        path
    }

    #[test]
    fn version_mismatch_carries_exact_text() {
        let root = std::env::temp_dir().join(format!("dsh-launch-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let dsh = write_manifest(
            &root,
            "dsh-package.json",
            r#"{"version":"1.0.0","bin":"lib/bin.js"}"#,
        );
        let client = write_manifest(&root, "client-package.json", r#"{"version":"2.0.0"}"#);
        let error = resolve_dsh_bin_from_manifests(&dsh, &client).unwrap_err();
        assert_eq!(
            error.message(),
            "dsh SDK client 2.0.0 requires the same dsh version, got 1.0.0"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn missing_bin_declaration_is_exact() {
        let root = std::env::temp_dir().join(format!("dsh-launch-test-bin-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let dsh = write_manifest(&root, "dsh-package.json", r#"{"version":"1.0.0"}"#);
        let client = write_manifest(&root, "client-package.json", r#"{"version":"1.0.0"}"#);
        let error = resolve_dsh_bin_from_manifests(&dsh, &client).unwrap_err();
        assert_eq!(
            error.message(),
            "@deepseek-ai/dsh declares no dsh executable"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn lexical_resolution_normalizes_parent_segments() {
        assert_eq!(
            lexical_resolve(Path::new("/tmp/caller"), Path::new("../second.yml")),
            PathBuf::from("/tmp/second.yml")
        );
        assert_eq!(
            lexical_resolve(Path::new("/tmp/caller"), Path::new("./first.yml")),
            PathBuf::from("/tmp/caller/first.yml")
        );
        assert_eq!(
            lexical_resolve(Path::new("/tmp/caller"), Path::new("/abs/path")),
            PathBuf::from("/abs/path")
        );
    }

    #[test]
    fn argv_and_environment_layer_exactly() {
        let caller = Path::new("/tmp/sdk-launch-caller");
        let mut options = HarnessClientOptions {
            dsh_bin: Some(PathBuf::from("./bin/dsh")),
            profile: Some("custom-sdk".into()),
            patches: vec![PathBuf::from("./first.yml"), PathBuf::from("../second.yml")],
            dsh_home: Some(PathBuf::from("./home")),
            process_cwd: Some(PathBuf::from("./worker")),
            ..HarnessClientOptions::default()
        };
        options.env = Some(HashMap::from([
            ("PATH".to_owned(), "/bin".to_owned()),
            ("DSH_HOME".to_owned(), "/stale".to_owned()),
        ]));
        let launch = resolve_dsh_launch(&options, caller, None).expect("launch");
        assert_eq!(
            launch.args,
            vec![
                "--profile",
                "custom-sdk",
                "--patch",
                "/tmp/sdk-launch-caller/first.yml",
                "--patch",
                "/tmp/second.yml",
            ]
        );
        assert_eq!(
            launch.command,
            std::path::PathBuf::from("/tmp/sdk-launch-caller/bin/dsh")
        );
        assert_eq!(
            launch.cwd,
            Some(PathBuf::from("/tmp/sdk-launch-caller/worker"))
        );
        assert_eq!(launch.description, r#"dsh profile "custom-sdk""#);
        let env = (launch.environment)();
        assert_eq!(
            env,
            HashMap::from([
                ("PATH".to_owned(), "/bin".to_owned()),
                (
                    "DSH_HOME".to_owned(),
                    "/tmp/sdk-launch-caller/home".to_owned()
                ),
            ])
        );
    }
}
