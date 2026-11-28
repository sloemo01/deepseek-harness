//! Windows desktop execution from native Windows or a WSL process.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use dsh_prelude::async_trait;
use dsh_prelude::serde_json;

use super::error::NativeError;
use super::native_build::NativeArchitecture;

/// DSH execution environment, independently of the Windows desktop it controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsHost {
    Windows,
    Wsl,
}

/// Injectable process and kernel facts; detection does not establish desktop availability.
#[derive(Clone, Debug, Default)]
pub struct HostEnvironmentFacts {
    pub platform: Option<String>,
    pub env: Option<HashMap<String, String>>,
    pub os_release: Option<String>,
}

/// Identify a Linux process running under Windows Subsystem for Linux.
///
/// Exact port of `isWsl` from `@deepseek-ai/dsh-native-command`: WSL markers are
/// `WSL_DISTRO_NAME` or `WSL_INTEROP` in the environment, or `microsoft` in the kernel
/// release, and only on a Linux host.
pub fn is_wsl(facts: &HostEnvironmentFacts) -> bool {
    let platform = facts
        .platform
        .clone()
        .unwrap_or_else(|| std::env::consts::OS.to_string());
    if platform != "linux" {
        return false;
    }
    let env_present = match &facts.env {
        Some(env) => env.contains_key("WSL_DISTRO_NAME") || env.contains_key("WSL_INTEROP"),
        None => {
            std::env::var_os("WSL_DISTRO_NAME").is_some()
                || std::env::var_os("WSL_INTEROP").is_some()
        }
    };
    if env_present {
        return true;
    }
    let release = facts.os_release.clone().unwrap_or_else(kernel_release);
    release.to_lowercase().contains("microsoft")
}

fn kernel_release() -> String {
    std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default()
}

/// Resolve the Host before compiling or launching native code.
///
/// Exact port of `windowsHost`: ordinary Linux has no Windows desktop provider.
pub fn windows_host(facts: &HostEnvironmentFacts) -> Result<WindowsHost, NativeError> {
    let platform = facts
        .platform
        .clone()
        .unwrap_or_else(|| std::env::consts::OS.to_string());
    if platform == "win32" {
        return Ok(WindowsHost::Windows);
    }
    if is_wsl(facts) {
        return Ok(WindowsHost::Wsl);
    }
    Err(NativeError::new(
        "UNSUPPORTED",
        "Windows Computer Use requires native Windows or WSL; ordinary Linux is unsupported",
    ))
}

/// PowerShell capability query, byte-identical with the oracle script.
pub const WSL_CAPABILITY_SCRIPT: &str = "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); @{ architecture = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString().ToLowerInvariant(); cache = [IO.Path]::Combine([Environment]::GetFolderPath('LocalApplicationData'), 'DeepSeekHarness', 'cua') } | ConvertTo-Json -Compress";

/// Outcome of one managed WSL query command.
#[derive(Clone, Debug)]
pub struct WslCommandOutcome {
    pub exit_code: Option<i32>,
    pub signal: Option<String>,
    pub stdout: String,
    pub stderr: String,
    /// Whether the managed process range exited after termination, mirroring `waitForExit`.
    pub process_range_exited: bool,
}

/// Narrow cross-lane facade for the managed subprocess runtime: the Windows provider
/// needs bounded fire-and-join execution of Windows interoperation queries. The
/// integration layer implements this over `dsh-subprocess`; tests use fixtures exactly
/// like the TypeScript suite.
#[async_trait]
pub trait WslCommandRunner: Send + Sync {
    /// Spawn argv with stdin ignored and bounded stdout/stderr, join completion,
    /// terminate the process range, and report whether the range exited.
    async fn run(&self, argv: &[String]) -> Result<WslCommandOutcome, String>;
}

/// Cancellation facade mirroring the `AbortSignal` checks in preparation. The reason
/// string is reported verbatim, as `signal.reason` is in TypeScript.
#[derive(Clone, Debug, Default)]
pub struct PreparationSignal {
    reason: Option<std::sync::Arc<String>>,
}

impl PreparationSignal {
    pub fn new() -> Self {
        Self { reason: None }
    }
    pub fn abort(&mut self, reason: &str) {
        self.reason = Some(std::sync::Arc::new(reason.to_string()));
    }
    /// Mirrors `signal.throwIfAborted()`: the abort reason becomes the failure.
    pub fn throw_if_aborted(&self) -> Result<(), PreparationAborted> {
        match &self.reason {
            Some(reason) => Err(PreparationAborted((**reason).clone())),
            None => Ok(()),
        }
    }
}

/// Abort reason delivered as the operation failure, as in TypeScript.
#[derive(Debug)]
pub struct PreparationAborted(pub String);

impl std::fmt::Display for PreparationAborted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PreparationAborted {}

/// Failure of WSL preparation; the outer message always carries the exact oracle wrap.
#[derive(Debug)]
pub enum WslPreparationError {
    Aborted(PreparationAborted),
    Native(NativeError),
}

impl std::fmt::Display for WslPreparationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Aborted(error) => write!(f, "{error}"),
            Self::Native(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for WslPreparationError {}

/// Windows architecture and WSL-visible cache directory on the Windows filesystem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WslPreparationResult {
    pub architecture: NativeArchitecture,
    pub cache_directory: String,
}

/// One managed command exactly as the private `command()` helper in windows-host.ts:
/// nonzero exit or a signal is an interoperation failure carrying stderr or the exit
/// code; the process range is always terminated and must exit.
async fn command(runner: &dyn WslCommandRunner, argv: &[String]) -> Result<String, NativeError> {
    let outcome = runner.run(argv).await.map_err(|error| {
        NativeError::new(
            "WSL_INTEROP",
            format!("Windows interoperation failed: {error}"),
        )
    })?;
    if outcome.exit_code != Some(0) || outcome.signal.is_some() {
        let detail = if outcome.stderr.is_empty() {
            outcome
                .exit_code
                .map(|code| code.to_string())
                .unwrap_or_else(|| "null".to_string())
        } else {
            outcome.stderr.clone()
        };
        return Err(NativeError::new(
            "WSL_INTEROP",
            format!("Windows interoperation failed: {detail}"),
        ));
    }
    if !outcome.process_range_exited {
        return Err(NativeError::new(
            "NATIVE_CLEANUP",
            "Windows preparation process did not exit",
        ));
    }
    Ok(outcome.stdout.trim().to_string())
}

/// Node `win32.isAbsolute`: a drive letter followed by a separator, or a UNC path.
pub fn win32_is_absolute(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() >= 2
        && (bytes[0] == b'/' || bytes[0] == b'\\')
        && (bytes[1] == b'/' || bytes[1] == b'\\')
    {
        return true;
    }
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\')
}

/// Verify that WSL can start Windows programs and resolve the Windows runtime architecture.
///
/// Exact port of `prepareWsl`: the PowerShell capability output is validated before use,
/// the cache path is translated through `wslpath` without shell interpolation, and every
/// failure is wrapped in the interoperation diagnostic while abort reasons pass through.
pub async fn prepare_wsl(
    runner: &dyn WslCommandRunner,
    powershell_path: &str,
    signal: &PreparationSignal,
) -> Result<WslPreparationResult, WslPreparationError> {
    match prepare_wsl_inner(runner, powershell_path, signal).await {
        Ok(result) => Ok(result),
        Err(WslPreparationError::Aborted(error)) => Err(WslPreparationError::Aborted(error)),
        Err(WslPreparationError::Native(cause)) => {
            // Mirrors `catch` + `throw new NativeError('WSL_INTEROP', ..., { cause })`.
            Err(WslPreparationError::Native(NativeError::with_cause(
                "WSL_INTEROP",
                "WSL cannot prepare Windows Computer Use; check Windows interoperation and windowsPowerShellPath",
                cause,
            )))
        }
    }
}

async fn prepare_wsl_inner(
    runner: &dyn WslCommandRunner,
    powershell_path: &str,
    signal: &PreparationSignal,
) -> Result<WslPreparationResult, WslPreparationError> {
    signal
        .throw_if_aborted()
        .map_err(WslPreparationError::Aborted)?;
    let argv = vec![
        powershell_path.to_string(),
        "-NoProfile".to_string(),
        "-NonInteractive".to_string(),
        "-Command".to_string(),
        WSL_CAPABILITY_SCRIPT.to_string(),
    ];
    let output = command(runner, &argv)
        .await
        .map_err(WslPreparationError::Native)?;
    let parsed: serde_json::Value = serde_json::from_str(&output).map_err(|error| {
        WslPreparationError::Native(NativeError::with_cause(
            "WSL_INTEROP",
            "Invalid Windows capability output",
            super::error::PlainError(error.to_string()),
        ))
    })?;
    let object = parsed.as_object().ok_or_else(|| {
        WslPreparationError::Native(NativeError::new(
            "WSL_INTEROP",
            "Invalid Windows capability output",
        ))
    })?;
    let architecture = match object.get("architecture").and_then(|value| value.as_str()) {
        Some("x64") => NativeArchitecture::X64,
        Some("arm64") => NativeArchitecture::Arm64,
        _ => {
            return Err(WslPreparationError::Native(NativeError::new(
                "WSL_INTEROP",
                "Invalid Windows capability output",
            )));
        }
    };
    let cache = object
        .get("cache")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    if !win32_is_absolute(cache) {
        return Err(WslPreparationError::Native(NativeError::new(
            "WSL_INTEROP",
            "Invalid Windows capability output",
        )));
    }
    let cache_directory = command(
        runner,
        &["wslpath".to_string(), "-u".to_string(), cache.to_string()],
    )
    .await
    .map_err(WslPreparationError::Native)?;
    if !cache_directory.starts_with('/') {
        return Err(WslPreparationError::Native(NativeError::new(
            "WSL_INTEROP",
            "wslpath did not return an absolute cache directory",
        )));
    }
    signal
        .throw_if_aborted()
        .map_err(WslPreparationError::Aborted)?;
    Ok(WslPreparationResult {
        architecture,
        cache_directory,
    })
}

fn hex_digest(bytes: &[u8]) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Retain the helper on the Windows filesystem so Explorer can launch the shared desktop service.
///
/// Exact port of `retainWslHelper`: the cache entry is content-addressed by the helper's
/// SHA-256 digest, an existing entry with different bytes is a startup failure, other
/// read failures propagate, and a missing entry is written atomically with mode 0o755.
pub async fn retain_wsl_helper(
    helper_path: &Path,
    cache_directory: &Path,
    signal: &PreparationSignal,
) -> Result<PathBuf, Box<dyn std::error::Error + Send + Sync>> {
    let bytes = tokio::fs::read(helper_path).await?;
    let digest = hex_digest(&bytes);
    let directory = cache_directory.join(&digest);
    let retained = directory.join("dsh-cua-windows.exe");
    tokio::fs::create_dir_all(&directory).await?;
    let existing = match tokio::fs::read(&retained).await {
        Ok(existing) => Some(existing),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(Box::new(error)),
    };
    signal.throw_if_aborted()?;
    if let Some(existing) = &existing {
        if existing != &bytes {
            return Err(Box::new(NativeError::new(
                "NATIVE_STARTUP",
                "The cached Windows helper does not match its executable digest",
            )));
        }
    }
    if existing.is_none() {
        write_file_atomic(&retained, &bytes).await?;
    }
    signal.throw_if_aborted()?;
    Ok(retained)
}

/// Atomic write through a sibling temporary file and rename, mirroring `writeFileAtomic`.
async fn write_file_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_extension("tmp-write");
    {
        use tokio::io::AsyncWriteExt;
        let mut file = tokio::fs::File::create(&temporary).await?;
        file.write_all(bytes).await?;
        file.sync_all().await?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o755)).await?;
    }
    tokio::fs::rename(&temporary, path).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::uuid;
    use std::sync::Mutex;

    #[test]
    fn distinguishes_windows_wsl_and_ordinary_linux() {
        let mut env = HashMap::new();
        env.insert("WSL_DISTRO_NAME".to_string(), "Ubuntu".to_string());
        assert_eq!(
            windows_host(&HostEnvironmentFacts {
                platform: Some("win32".into()),
                env: Some(env),
                os_release: None,
            })
            .unwrap(),
            WindowsHost::Windows
        );
        assert_eq!(
            windows_host(&HostEnvironmentFacts {
                platform: Some("linux".into()),
                env: Some(HashMap::new()),
                os_release: Some("6.6.87-microsoft-standard-WSL2".into()),
            })
            .unwrap(),
            WindowsHost::Wsl
        );
        let error = windows_host(&HostEnvironmentFacts {
            platform: Some("linux".into()),
            env: Some(HashMap::new()),
            os_release: Some("6.8.0-generic".into()),
        })
        .unwrap_err();
        assert!(
            error.message.contains("ordinary Linux"),
            "{}",
            error.message
        );
        assert_eq!(
            error.message,
            "UNSUPPORTED: Windows Computer Use requires native Windows or WSL; ordinary Linux is unsupported"
        );
    }

    struct Fixture {
        output: String,
        exit_code: i32,
        translated: String,
        calls: Mutex<Vec<Vec<String>>>,
        range_exits: bool,
    }

    #[async_trait]
    impl WslCommandRunner for Fixture {
        async fn run(&self, argv: &[String]) -> Result<WslCommandOutcome, String> {
            self.calls.lock().unwrap().push(argv.to_vec());
            let text = if argv[0] == "wslpath" {
                self.translated.clone()
            } else {
                self.output.clone()
            };
            Ok(WslCommandOutcome {
                exit_code: Some(self.exit_code),
                signal: None,
                stdout: format!("{text}\n"),
                stderr: String::new(),
                process_range_exited: self.range_exits,
            })
        }
    }

    fn fixture() -> Fixture {
        Fixture {
            output: "{\"architecture\":\"arm64\",\"cache\":\"C:\\\\Users\\\\test user\\\\AppData\\\\Local\\\\DeepSeekHarness\\\\cua\"}".into(),
            exit_code: 0,
            translated: "/mnt/c/Users/test user/AppData/Local/DeepSeekHarness/cua".into(),
            calls: Mutex::new(Vec::new()),
            range_exits: true,
        }
    }

    #[tokio::test]
    async fn uses_the_windows_architecture_and_translates_the_cache() {
        let f = fixture();
        let result = prepare_wsl(&f, "powershell.exe", &PreparationSignal::new())
            .await
            .unwrap();
        assert_eq!(result.architecture, NativeArchitecture::Arm64);
        assert_eq!(
            result.cache_directory,
            "/mnt/c/Users/test user/AppData/Local/DeepSeekHarness/cua"
        );
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[1],
            vec![
                "wslpath".to_string(),
                "-u".to_string(),
                "C:\\Users\\test user\\AppData\\Local\\DeepSeekHarness\\cua".to_string()
            ]
        );
        assert_eq!(calls[0][0], "powershell.exe");
        assert_eq!(
            calls[0][1..],
            [
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                WSL_CAPABILITY_SCRIPT
            ]
        );
    }

    #[tokio::test]
    async fn rejects_invalid_capability_output_before_using_it_as_a_path() {
        for output in [
            "not json".to_string(),
            "{\"architecture\":\"ia32\",\"cache\":\"C:\\\\cache\"}".to_string(),
            "{\"architecture\":\"x64\",\"cache\":\"relative\"}".to_string(),
        ] {
            let f = Fixture {
                output,
                ..fixture()
            };
            let error = prepare_wsl(&f, "powershell.exe", &PreparationSignal::new())
                .await
                .unwrap_err();
            assert!(error.to_string().contains("WSL cannot prepare"), "{error}");
            assert_eq!(f.calls.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn reports_unavailable_interoperation_without_path_conversion() {
        let f = Fixture {
            exit_code: 1,
            ..fixture()
        };
        let error = prepare_wsl(&f, "powershell.exe", &PreparationSignal::new())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("WSL cannot prepare"), "{error}");
        assert_eq!(f.calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn rejects_a_relative_wsl_cache_directory() {
        let f = Fixture {
            translated: "relative".into(),
            ..fixture()
        };
        let error = prepare_wsl(&f, "powershell.exe", &PreparationSignal::new())
            .await
            .unwrap_err();
        let text = error.to_string();
        assert!(text.contains("WSL cannot prepare"), "{text}");
        match error {
            WslPreparationError::Native(outer) => {
                let cause = outer.cause.as_ref().expect("cause");
                assert_eq!(
                    cause.to_string(),
                    "WSL_INTEROP: wslpath did not return an absolute cache directory"
                );
            }
            other => panic!("unexpected {other}"),
        }
    }

    #[tokio::test]
    async fn rejects_canceled_preparation_before_starting_a_command() {
        let f = fixture();
        let mut signal = PreparationSignal::new();
        signal.abort("provider unloaded");
        let error = prepare_wsl(&f, "powershell.exe", &signal)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "provider unloaded");
        assert!(f.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn reports_process_cleanup_failures() {
        let f = Fixture {
            range_exits: false,
            ..fixture()
        };
        let error = prepare_wsl(&f, "powershell.exe", &PreparationSignal::new())
            .await
            .unwrap_err();
        match error {
            WslPreparationError::Native(outer) => {
                let cause = outer.cause.as_ref().expect("cause");
                assert!(cause.to_string().contains("NATIVE_CLEANUP"), "{cause}");
            }
            other => panic!("unexpected {other}"),
        }
    }

    #[test]
    fn win32_absolute_paths_match_node_semantics() {
        assert!(win32_is_absolute("C:\\Users\\x"));
        assert!(win32_is_absolute("C:/Users/x"));
        assert!(win32_is_absolute("\\\\server\\share"));
        assert!(!win32_is_absolute("relative"));
        assert!(!win32_is_absolute("C:cache"));
    }

    #[tokio::test]
    async fn retains_exact_helper_bytes_once_and_rejects_a_changed_cache() {
        let directory =
            std::env::temp_dir().join(format!("cua-wsl-cache-test-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&directory).await.unwrap();
        let helper = directory.join("source.exe");
        let bytes = b"signed payload bytes";
        tokio::fs::write(&helper, bytes).await.unwrap();
        let cache = directory.join("cache");
        let signal = PreparationSignal::new();
        let result = retain_wsl_helper(&helper, &cache, &signal).await.unwrap();
        assert_eq!(tokio::fs::read(&result).await.unwrap(), bytes);
        // Content-addressed retention is idempotent.
        assert_eq!(
            retain_wsl_helper(&helper, &cache, &signal).await.unwrap(),
            result
        );
        tokio::fs::write(&result, "changed").await.unwrap();
        let error = retain_wsl_helper(&helper, &cache, &signal)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("digest"), "{error}");
        tokio::fs::remove_dir_all(&directory).await.ok();
    }

    #[tokio::test]
    async fn propagates_a_read_failure_for_an_existing_cache_entry() {
        let directory =
            std::env::temp_dir().join(format!("cua-wsl-eisdir-test-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&directory).await.unwrap();
        let helper = directory.join("source.exe");
        tokio::fs::write(&helper, "helper").await.unwrap();
        let signal = PreparationSignal::new();
        let retained = retain_wsl_helper(&helper, &directory, &signal)
            .await
            .unwrap();
        tokio::fs::remove_file(&retained).await.unwrap();
        tokio::fs::create_dir_all(&retained).await.unwrap();
        let error = retain_wsl_helper(&helper, &directory, &signal)
            .await
            .unwrap_err();
        assert!(!error.to_string().contains("digest"), "{error}");
        tokio::fs::remove_dir_all(&directory).await.ok();
    }
}
