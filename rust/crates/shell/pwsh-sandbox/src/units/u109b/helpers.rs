use dsh_prelude::serde_json::Value;
use dsh_subprocess_subprocess::ProcessOutcome;
use std::borrow::Cow;
use std::ffi::OsStr;
use std::io;
use std::path::Path;

/** Structured runner-failure evidence supplied by a confining backend. */
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunnerFailureRule {
    /** Nonzero process exit codes on which this rule may match; `None` permits any nonzero exit. */
    pub allowed_exit_codes: Option<Vec<i32>>,
    /** Non-empty substrings identifying a fatal runner diagnostic on one stderr line. */
    pub fatal_signatures: Vec<String>,
    /** Benign stderr lines excluded by exact full-line equality before fatal matching. */
    pub informational_lines: Option<Vec<String>>,
}

/** Fatal runner evidence retained for infrastructure-error detail. */
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunnerFailureMatch {
    /** The original stderr line that matched a fatal signature. */
    pub detail: String,
}

/** The settled-run fields consumed by denial classification. */
pub trait RunResultView {
    /** Process exit code; `None` means signal termination or preparation expiry. */
    fn exit_code(&self) -> Option<i32>;
    /** Collected stderr text. */
    fn stderr_text(&self) -> Cow<'_, str>;
}

impl RunResultView for ProcessOutcome {
    fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }

    fn stderr_text(&self) -> Cow<'_, str> {
        self.stderr.text()
    }
}

impl RunResultView for (Option<i32>, &str) {
    fn exit_code(&self) -> Option<i32> {
        self.0
    }

    fn stderr_text(&self) -> Cow<'_, str> {
        Cow::Borrowed(self.1)
    }
}

/** Whether the caller-owned spawn cwd can be entered. */
fn is_usable_workdir(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        unsafe extern "C" {
            fn access(
                path: *const std::os::raw::c_char,
                mode: std::os::raw::c_int,
            ) -> std::os::raw::c_int;
        }
        const X_OK: std::os::raw::c_int = 1;
        let bytes = path.as_os_str().as_bytes();
        if bytes.contains(&0) {
            return false;
        }
        let mut path = bytes.to_vec();
        path.push(0);
        unsafe { access(path.as_ptr().cast(), X_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn executable_spawn_code(code: &str) -> bool {
    code == "EACCES" || code == "ENOENT"
}

/**
 * Attribute only ENOENT/EACCES failures whose path or syscall identifies argv[0]
 * after independently ruling out the caller-owned cwd. `error` is the JSON object
 * projection of the original spawn rejection (`code`, optional `path`, and
 * `syscall` fields), matching the TypeScript unknown-error seam.
 */
pub fn is_runner_spawn_failure(
    error: &Value,
    runner_program: Option<&str>,
    workdir: &Path,
) -> bool {
    let Some(runner_program) = runner_program else {
        return false;
    };
    if !is_usable_workdir(workdir) {
        return false;
    }
    let Some(object) = error.as_object() else {
        return false;
    };
    let Some(code) = object.get("code").and_then(Value::as_str) else {
        return false;
    };
    if !executable_spawn_code(code) {
        return false;
    }
    let Some(syscall) = object.get("syscall").and_then(Value::as_str) else {
        return false;
    };
    let exact_syscall = format!("spawn {runner_program}");
    match object.get("path") {
        None => syscall == exact_syscall,
        Some(Value::String(path)) => {
            !path.is_empty()
                && path == runner_program
                && (syscall == "spawn" || syscall == exact_syscall)
        }
        Some(_) => false,
    }
}

/**
 * Rust `io::Error` spawn failures do not carry Node's `path`/`syscall` fields.
 * Once the workdir has been ruled out, `NotFound` and `PermissionDenied` are
 * the same executable-resolution and execute-permission evidence those fields
 * establish on the TypeScript seam.
 */
pub fn is_runner_io_spawn_failure(
    error: &io::Error,
    runner_program: Option<&OsStr>,
    workdir: &Path,
) -> bool {
    if runner_program.is_none() || !is_usable_workdir(workdir) {
        return false;
    }
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
    )
}

/**
 * Classify a failed run against the selected backend's denial dialect.
 */
pub fn classify_denial<R, S>(result: &R, signatures: &[S]) -> bool
where
    R: RunResultView + ?Sized,
    S: AsRef<str>,
{
    matches_signature(result.exit_code(), &result.stderr_text(), signatures)
}

/**
 * Classify one settled process against structured runner-failure rules. Each
 * rule requires a nonzero exit, its optional exit-code gate, and a fatal
 * signature on one stderr line after exact informational lines are excluded.
 */
pub fn classify_runner_failure(
    exit_code: Option<i32>,
    stderr: &str,
    rules: &[RunnerFailureRule],
) -> Option<RunnerFailureMatch> {
    let exit_code = exit_code?;
    if exit_code == 0 {
        return None;
    }
    for rule in rules {
        if rule
            .allowed_exit_codes
            .as_ref()
            .is_some_and(|allowed| !allowed.contains(&exit_code))
        {
            continue;
        }
        let informational_lines = rule
            .informational_lines
            .iter()
            .flatten()
            .map(|line| line.to_lowercase())
            .collect::<std::collections::BTreeSet<_>>();
        let fatal_signatures = rule
            .fatal_signatures
            .iter()
            .filter(|signature| !signature.trim().is_empty())
            .map(|signature| signature.to_lowercase())
            .collect::<Vec<_>>();
        for line in stderr.split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            let lowered = line.to_lowercase();
            if informational_lines.contains(&lowered) {
                continue;
            }
            if fatal_signatures
                .iter()
                .any(|signature| lowered.contains(signature))
            {
                return Some(RunnerFailureMatch {
                    detail: line.to_string(),
                });
            }
        }
    }
    None
}

/**
 * Match a non-zero exit against case-insensitive stderr signatures.
 */
pub fn matches_signature<S>(exit_code: Option<i32>, stderr: &str, signatures: &[S]) -> bool
where
    S: AsRef<str>,
{
    if exit_code.is_none_or(|code| code == 0) {
        return false;
    }
    let lowered = stderr.to_lowercase();
    signatures
        .iter()
        .any(|signature| lowered.contains(&signature.as_ref().to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "dsh-pwsh-sandbox-u109b-{}-{unique}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn runner_spawn_failure_requires_runner_evidence_and_usable_workdir() {
        let workdir = temp_dir();
        for runner in ["/bin/node", "node", "./sandbox-runner"] {
            for code in ["ENOENT", "EACCES"] {
                assert!(is_runner_spawn_failure(
                    &json!({"code": code, "syscall": format!("spawn {runner}"), "path": runner}),
                    Some(runner),
                    &workdir,
                ));
            }
            assert!(is_runner_spawn_failure(
                &json!({"code": "ENOENT", "syscall": format!("spawn {runner}")}),
                Some(runner),
                &workdir,
            ));
            assert!(is_runner_spawn_failure(
                &json!({"code": "ENOENT", "syscall": "spawn", "path": runner}),
                Some(runner),
                &workdir,
            ));
        }
        assert!(!is_runner_spawn_failure(
            &json!({"code": "ENOENT", "syscall": "spawn", "path": "other"}),
            Some("node"),
            &workdir,
        ));
        assert!(!is_runner_spawn_failure(
            &json!({"code": "EMFILE", "syscall": "spawn", "path": "node"}),
            Some("node"),
            &workdir,
        ));
        assert!(!is_runner_spawn_failure(
            &json!({"code": "ENOENT", "path": "node"}),
            Some("node"),
            &workdir,
        ));
        assert!(!is_runner_spawn_failure(
            &json!({"code": "ENOENT", "syscall": "spawn"}),
            Some("node"),
            &workdir.join("missing"),
        ));
        assert!(!is_runner_spawn_failure(
            &json!("boom"),
            Some("node"),
            &workdir,
        ));
        assert!(!is_runner_spawn_failure(
            &Value::Null,
            Some("node"),
            &workdir,
        ));
        let file = workdir.join("a-file");
        fs::write(&file, "x").unwrap();
        assert!(!is_runner_spawn_failure(
            &json!({"code": "ENOENT", "syscall": "spawn", "path": "node"}),
            Some("node"),
            &file,
        ));
        fs::remove_dir_all(&workdir).unwrap();
    }

    #[test]
    fn runner_failure_rules_gate_exit_skip_informational_and_preserve_detail() {
        let rules = vec![RunnerFailureRule {
            allowed_exit_codes: Some(vec![127]),
            fatal_signatures: vec!["fake-runner: ".into()],
            informational_lines: Some(vec!["fake-runner: partial enforcement".into()]),
        }];
        assert_eq!(
            classify_runner_failure(
                Some(127),
                "fake-runner: partial enforcement\nfake-runner: profile refused\n",
                &rules,
            ),
            Some(RunnerFailureMatch {
                detail: "fake-runner: profile refused".into()
            })
        );
        assert!(classify_runner_failure(Some(0), "fake-runner: x", &rules).is_none());
        assert!(classify_runner_failure(None, "fake-runner: x", &rules).is_none());
        assert!(classify_runner_failure(Some(1), "fake-runner: x", &rules).is_none());
        assert!(classify_runner_failure(Some(127), "clean output", &rules).is_none());
        assert!(
            classify_runner_failure(
                Some(127),
                "fake-runner: x",
                &[RunnerFailureRule {
                    fatal_signatures: vec!["  ".into()],
                    ..Default::default()
                }],
            )
            .is_none()
        );
    }

    #[test]
    fn denial_signatures_match_only_nonzero_exits_case_insensitively() {
        assert!(matches_signature(
            Some(1),
            "Access to the path is denied.",
            &["access to the path"]
        ));
        assert!(matches_signature(
            Some(1),
            "ACCESS IS DENIED.",
            &["access is denied"]
        ));
        assert!(!matches_signature(Some(1), "clean", &["access is denied"]));
        assert!(!matches_signature(
            Some(0),
            "access is denied",
            &["access is denied"]
        ));
        assert!(!matches_signature(
            None,
            "access is denied",
            &["access is denied"]
        ));
    }
}
