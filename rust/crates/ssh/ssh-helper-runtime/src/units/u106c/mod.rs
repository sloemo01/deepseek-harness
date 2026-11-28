//! Private process-carrier dispatch for the SSH helper and its managed workers.
//!
//! The TypeScript carrier resolves its three entry modules dynamically. The
//! native port keeps that selection logic here and receives the three native
//! entry programs explicitly, so integration can bind them without a JavaScript
//! module loader.

use dsh_prelude::{
    anyhow::{Context as _, Result, anyhow},
    async_trait,
};
use dsh_subprocess_subprocess::units::u111c::InteractiveChild;
use dsh_subprocess_subprocess::{RunningProcess, SpawnSpec};
use serde_json::Value;
use std::{
    ffi::{OsStr, OsString},
    fmt, fs, io,
    path::{Path, PathBuf},
};

pub const SUBPROCESS_RUNNER_ENV: &str = "DSH_SUBPROCESS_RUNNER";
pub const PTC_RUNTIME_NODE_ENV: &str = "DSH_PTC_RUNTIME_NODE";
pub const NOT_PACKAGED_MESSAGE: &str = "SSH helper runtime must run from its packaged executable";

#[derive(Debug)]
pub struct RemoteError {
    pub code: Option<String>,
    pub message: String,
}
impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for RemoteError {}

pub trait Transport: Send + Sync {
    fn request(&self, method: &'static str, params: Value) -> Result<Value, RemoteError>;
    fn spawn(&self, spec: SpawnSpec) -> io::Result<Box<dyn RunningProcess>>;
    fn spawn_interactive(&self, spec: SpawnSpec) -> io::Result<InteractiveChild>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Entry<'a> {
    Helper,
    SubprocessRunner(&'a OsStr),
    PtcWorker,
}

pub fn select_entry<'a>(ptc: Option<&OsStr>, runner: Option<&'a OsStr>) -> Entry<'a> {
    if ptc == Some(OsStr::new("1")) {
        Entry::PtcWorker
    } else if let Some(runner) = runner {
        Entry::SubprocessRunner(runner)
    } else {
        Entry::Helper
    }
}

pub trait Entrypoints {
    fn helper(&self) -> io::Result<()>;
    fn subprocess_runner(&self, selection: &OsStr) -> io::Result<()>;
    fn ptc_worker(&self) -> io::Result<()>;
}

pub fn dispatch(entry: Entry<'_>, programs: &impl Entrypoints) -> io::Result<()> {
    match entry {
        Entry::Helper => programs.helper(),
        Entry::SubprocessRunner(selection) => programs.subprocess_runner(selection),
        Entry::PtcWorker => programs.ptc_worker(),
    }
}

/// Native resource resolution normally performed by the carrier's Node module
/// resolution hook. `platform_package` retains the exact package specifier so
/// diagnostics and integration adapters can compare the original resolution
/// request with the physical manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeModuleResolution {
    pub manifest_path: PathBuf,
    pub platform_package: String,
}

/// Return the exact Node platform spelling used in the native package
/// specifier. Rust target spellings that differ from Node are mapped;
/// remaining target names already use the same spelling.
pub fn node_platform_name() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        "illumos" | "solaris" => "sunos",
        platform => platform,
    }
}

/// Return the exact Node architecture spelling used in the native package
/// specifier for the binary being executed.
pub fn node_architecture_name() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        "powerpc64" => "ppc64",
        "loongarch64" => "loong64",
        architecture => architecture,
    }
}

/// Format the package specifier exactly as the TypeScript carrier does.
pub fn native_platform_package_for(platform: &str, architecture: &str) -> String {
    format!("@deepseek-ai/node-addon-system-{platform}-{architecture}/package.json")
}

/// Locate the co-shipped native package manifest relative to the physical
/// executable, matching `join(dirname(process.execPath), 'native', 'system',
/// 'package.json')` for the absolute executable paths used by the artifact.
pub fn native_manifest_path(executable: &Path) -> PathBuf {
    executable
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("native")
        .join("system")
        .join("package.json")
}

/// Host process operations required by the private dispatcher. Implementations
/// are process-entry infrastructure, not general environment mutation
/// utilities.
pub trait RuntimePlatform: Send + Sync {
    fn is_packaged(&self) -> bool;
    fn executable_path(&self) -> io::Result<PathBuf>;
    fn variable(&self, name: &str) -> Option<OsString>;
    fn remove_variable(&self, name: &str);
}

/// The running native executable. A compiled native carrier is itself the
/// packaged boundary, so the production adapter reports `packaged`; tests and
/// integration adapters that retain a separate package detector may implement
/// [`RuntimePlatform`] directly.
#[derive(Debug, Clone, Copy)]
pub struct ProcessRuntime {
    packaged: bool,
}

impl ProcessRuntime {
    pub fn new(packaged: bool) -> Self {
        Self { packaged }
    }

    pub fn packaged() -> Self {
        Self::new(true)
    }
}

impl Default for ProcessRuntime {
    fn default() -> Self {
        Self::packaged()
    }
}

/// Node exposes Unix environment bytes as UTF-8 strings, replacing malformed
/// input. Preserve that lossless-for-valid-UTF-8 representation before runner
/// selections cross into the native implementation.
fn node_environment_value(value: OsString) -> OsString {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        OsString::from(String::from_utf8_lossy(value.as_bytes()).into_owned())
    }
    #[cfg(not(unix))]
    {
        value
    }
}

impl RuntimePlatform for ProcessRuntime {
    fn is_packaged(&self) -> bool {
        self.packaged
    }

    fn executable_path(&self) -> io::Result<PathBuf> {
        std::env::current_exe()
    }

    fn variable(&self, name: &str) -> Option<OsString> {
        std::env::var_os(name).map(node_environment_value)
    }

    fn remove_variable(&self, name: &str) {
        // SAFETY: this private process-carrier entry performs the same startup
        // environment consumption as the TypeScript bootstrap. It must run
        // before application code creates threads that read or mutate the
        // process environment; the carrier itself does not do so before this
        // point.
        unsafe { std::env::remove_var(name) }
    }
}

/// Native equivalents of the three dynamically imported TypeScript entry
/// modules. An implementation completes each future at the same point as the
/// source operation it binds: module evaluation for the side-effect helper and
/// PTC entries, or cleanup completion for the explicitly awaited subprocess
/// runner invocation.
#[async_trait]
pub trait RuntimeEntrypoints: Send + Sync {
    async fn helper(&self, resolution: &NativeModuleResolution) -> Result<()>;
    async fn subprocess_runner(
        &self,
        selection: &OsStr,
        resolution: &NativeModuleResolution,
    ) -> Result<()>;
    async fn ptc_worker(&self, resolution: &NativeModuleResolution) -> Result<()>;
}

/// Dispatch the co-shipped helper or worker once from the packaged native
/// executable, using the real process environment.
pub async fn run_ssh_helper_runtime<E>(entrypoints: &E) -> Result<()>
where
    E: RuntimeEntrypoints + ?Sized,
{
    let platform = ProcessRuntime::packaged();
    run_ssh_helper_runtime_with(&platform, entrypoints).await
}

/// Dispatch using an explicit platform adapter. This is the behavior-complete
/// core used by the production adapter and by deterministic tests.
pub async fn run_ssh_helper_runtime_with<P, E>(platform: &P, entrypoints: &E) -> Result<()>
where
    P: RuntimePlatform + ?Sized,
    E: RuntimeEntrypoints + ?Sized,
{
    if !platform.is_packaged() {
        return Err(anyhow!(NOT_PACKAGED_MESSAGE));
    }

    // Landlock and the PTY launcher execute from real files beside the
    // executable, not from virtualized carrier storage.
    let executable = platform
        .executable_path()
        .context("resolve the SSH helper executable path")?;
    let manifest_path = native_manifest_path(&executable);
    fs::metadata(&manifest_path).with_context(|| {
        format!(
            "stat the SSH helper native manifest {}",
            manifest_path.display()
        )
    })?;
    let resolution = NativeModuleResolution {
        manifest_path,
        platform_package: native_platform_package_for(
            node_platform_name(),
            node_architecture_name(),
        ),
    };

    // Consume the runner selection before either worker starts. The source
    // deletes it unconditionally; the PTC variable is deleted only after an
    // exact `1` opt-in selects the PTC worker.
    let selection = platform.variable(SUBPROCESS_RUNNER_ENV);
    platform.remove_variable(SUBPROCESS_RUNNER_ENV);
    let ptc = platform.variable(PTC_RUNTIME_NODE_ENV);
    match select_entry(ptc.as_deref(), selection.as_deref()) {
        Entry::PtcWorker => {
            platform.remove_variable(PTC_RUNTIME_NODE_ENV);
            entrypoints.ptc_worker(&resolution).await
        }
        Entry::SubprocessRunner(selection) => {
            entrypoints.subprocess_runner(selection, &resolution).await
        }
        Entry::Helper => entrypoints.helper(&resolution).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures::executor::block_on;
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn selects_ptc_only_for_exact_opt_in_and_before_subprocess_runner() {
        let one = OsStr::new("1");
        let zero = OsStr::new("0");
        let selection = OsStr::new("runner");
        assert_eq!(select_entry(Some(one), Some(selection)), Entry::PtcWorker);
        assert_eq!(
            select_entry(Some(zero), Some(selection)),
            Entry::SubprocessRunner(selection)
        );
        assert_eq!(select_entry(Some(zero), None), Entry::Helper);
    }

    #[cfg(unix)]
    #[test]
    fn unix_environment_values_use_node_utf8_replacement_semantics() {
        use std::os::unix::ffi::OsStringExt;
        assert_eq!(
            node_environment_value(OsString::from_vec(vec![b'a', 0xff, b'b'])),
            OsString::from("a�b")
        );
        assert_eq!(
            node_environment_value(OsString::from_vec(b"runner".to_vec())),
            OsString::from("runner")
        );
    }

    #[test]
    fn native_package_specifier_preserves_node_spellings() {
        assert_eq!(
            native_platform_package_for("linux", "x64"),
            "@deepseek-ai/node-addon-system-linux-x64/package.json"
        );
        assert_eq!(
            native_platform_package_for("darwin", "arm64"),
            "@deepseek-ai/node-addon-system-darwin-arm64/package.json"
        );
        #[cfg(target_arch = "x86_64")]
        assert_eq!(node_architecture_name(), "x64");
        #[cfg(target_arch = "aarch64")]
        assert_eq!(node_architecture_name(), "arm64");
        #[cfg(target_os = "linux")]
        assert_eq!(node_platform_name(), "linux");
        #[cfg(target_os = "macos")]
        assert_eq!(node_platform_name(), "darwin");
    }

    struct TempTree {
        root: PathBuf,
    }

    impl TempTree {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "dsh-ssh-helper-runtime-u106c-{}-{nonce}",
                std::process::id()
            ));
            fs::create_dir_all(root.join("native/system")).unwrap();
            fs::write(root.join("native/system/package.json"), "{}\n").unwrap();
            Self { root }
        }

        fn executable(&self) -> PathBuf {
            self.root.join("dsh-ssh-helper")
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[derive(Clone)]
    struct MemoryPlatform {
        packaged: bool,
        executable: PathBuf,
        variables: Arc<Mutex<BTreeMap<OsString, OsString>>>,
    }

    impl MemoryPlatform {
        fn new(executable: PathBuf, variables: &[(&str, &str)]) -> Self {
            Self {
                packaged: true,
                executable,
                variables: Arc::new(Mutex::new(
                    variables
                        .iter()
                        .map(|(key, value)| (OsString::from(key), OsString::from(value)))
                        .collect(),
                )),
            }
        }

        fn value(&self, name: &str) -> Option<OsString> {
            self.variables
                .lock()
                .unwrap()
                .get(OsStr::new(name))
                .cloned()
        }
    }

    impl RuntimePlatform for MemoryPlatform {
        fn is_packaged(&self) -> bool {
            self.packaged
        }

        fn executable_path(&self) -> io::Result<PathBuf> {
            Ok(self.executable.clone())
        }

        fn variable(&self, name: &str) -> Option<OsString> {
            self.variables
                .lock()
                .unwrap()
                .get(OsStr::new(name))
                .cloned()
        }

        fn remove_variable(&self, name: &str) {
            self.variables.lock().unwrap().remove(OsStr::new(name));
        }
    }

    struct RecordingEntries {
        platform: MemoryPlatform,
        invoked: Mutex<Vec<String>>,
        observed_runner: Mutex<Option<Option<OsString>>>,
        observed_ptc: Mutex<Option<Option<OsString>>>,
        resolution: Mutex<Option<NativeModuleResolution>>,
    }

    impl RecordingEntries {
        fn new(platform: MemoryPlatform) -> Self {
            Self {
                platform,
                invoked: Mutex::new(Vec::new()),
                observed_runner: Mutex::new(None),
                observed_ptc: Mutex::new(None),
                resolution: Mutex::new(None),
            }
        }
    }

    #[async_trait]
    impl RuntimeEntrypoints for RecordingEntries {
        async fn helper(&self, resolution: &NativeModuleResolution) -> Result<()> {
            self.invoked.lock().unwrap().push("helper".into());
            *self.resolution.lock().unwrap() = Some(resolution.clone());
            Ok(())
        }

        async fn subprocess_runner(
            &self,
            selection: &OsStr,
            resolution: &NativeModuleResolution,
        ) -> Result<()> {
            self.invoked
                .lock()
                .unwrap()
                .push(format!("runner:{}", selection.to_string_lossy()));
            *self.observed_runner.lock().unwrap() =
                Some(self.platform.value(SUBPROCESS_RUNNER_ENV));
            *self.observed_ptc.lock().unwrap() = Some(self.platform.value(PTC_RUNTIME_NODE_ENV));
            *self.resolution.lock().unwrap() = Some(resolution.clone());
            Ok(())
        }

        async fn ptc_worker(&self, resolution: &NativeModuleResolution) -> Result<()> {
            self.invoked.lock().unwrap().push("ptc".into());
            *self.observed_runner.lock().unwrap() =
                Some(self.platform.value(SUBPROCESS_RUNNER_ENV));
            *self.observed_ptc.lock().unwrap() = Some(self.platform.value(PTC_RUNTIME_NODE_ENV));
            *self.resolution.lock().unwrap() = Some(resolution.clone());
            Ok(())
        }
    }

    fn run<P>(platform: &P, entries: &RecordingEntries) -> Result<()>
    where
        P: RuntimePlatform + ?Sized,
    {
        block_on(run_ssh_helper_runtime_with(platform, entries))
    }

    #[test]
    fn ptc_precedes_runner_and_consumes_both_private_variables_before_entry() {
        let tree = TempTree::new();
        let platform = MemoryPlatform::new(
            tree.executable(),
            &[
                (SUBPROCESS_RUNNER_ENV, "runner"),
                (PTC_RUNTIME_NODE_ENV, "1"),
            ],
        );
        let entries = RecordingEntries::new(platform.clone());
        run(&platform, &entries).unwrap();
        assert_eq!(entries.invoked.lock().unwrap().as_slice(), ["ptc"]);
        assert_eq!(*entries.observed_runner.lock().unwrap(), Some(None));
        assert_eq!(*entries.observed_ptc.lock().unwrap(), Some(None));
        assert_eq!(platform.value(SUBPROCESS_RUNNER_ENV), None);
        assert_eq!(platform.value(PTC_RUNTIME_NODE_ENV), None);
    }

    #[test]
    fn runner_is_selected_even_when_empty_and_non_opt_in_ptc_remains() {
        let tree = TempTree::new();
        let platform = MemoryPlatform::new(
            tree.executable(),
            &[(SUBPROCESS_RUNNER_ENV, ""), (PTC_RUNTIME_NODE_ENV, "01")],
        );
        let entries = RecordingEntries::new(platform.clone());
        run(&platform, &entries).unwrap();
        assert_eq!(entries.invoked.lock().unwrap().as_slice(), ["runner:"]);
        assert_eq!(*entries.observed_runner.lock().unwrap(), Some(None));
        assert_eq!(
            *entries.observed_ptc.lock().unwrap(),
            Some(Some(OsString::from("01")))
        );
        assert_eq!(platform.value(SUBPROCESS_RUNNER_ENV), None);
        assert_eq!(platform.value(PTC_RUNTIME_NODE_ENV), Some("01".into()));
    }

    #[test]
    fn helper_is_default_and_receives_exact_native_resolution() {
        let tree = TempTree::new();
        let platform = MemoryPlatform::new(tree.executable(), &[]);
        let entries = RecordingEntries::new(platform.clone());
        run(&platform, &entries).unwrap();
        assert_eq!(entries.invoked.lock().unwrap().as_slice(), ["helper"]);
        let resolution = entries.resolution.lock().unwrap().clone().unwrap();
        assert_eq!(
            resolution.manifest_path,
            tree.root.join("native/system/package.json")
        );
        assert_eq!(
            resolution.platform_package,
            native_platform_package_for(node_platform_name(), node_architecture_name())
        );
    }

    #[test]
    fn unpackaged_invocation_fails_before_environment_or_entry_side_effects() {
        let tree = TempTree::new();
        let mut platform =
            MemoryPlatform::new(tree.executable(), &[(SUBPROCESS_RUNNER_ENV, "runner")]);
        platform.packaged = false;
        let entries = RecordingEntries::new(platform.clone());
        let error = run(&platform, &entries).unwrap_err();
        assert_eq!(error.to_string(), NOT_PACKAGED_MESSAGE);
        assert!(entries.invoked.lock().unwrap().is_empty());
        assert_eq!(
            platform.value(SUBPROCESS_RUNNER_ENV),
            Some(OsString::from("runner"))
        );
    }

    #[test]
    fn missing_native_manifest_fails_before_environment_or_entry_side_effects() {
        let root = std::env::temp_dir().join(format!(
            "dsh-ssh-helper-runtime-u106c-missing-{}",
            std::process::id()
        ));
        let platform = MemoryPlatform::new(
            root.join("dsh-ssh-helper"),
            &[(SUBPROCESS_RUNNER_ENV, "runner")],
        );
        let entries = RecordingEntries::new(platform.clone());
        let error = run(&platform, &entries).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("stat the SSH helper native manifest")
        );
        assert!(entries.invoked.lock().unwrap().is_empty());
        assert_eq!(
            platform.value(SUBPROCESS_RUNNER_ENV),
            Some(OsString::from("runner"))
        );
    }
}
