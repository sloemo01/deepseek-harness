//! Classify observed sandbox runner failures and file-effect denials.

use super::{RunnerFailureRule, javascript_trim};
use dsh_prelude::serde_json::Value;
use std::collections::BTreeSet;
use std::io;
use std::path::Path;

/** Fatal runner evidence retained for infrastructure-error detail. */
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunnerFailureMatch {
    /** The original stderr line that matched a fatal signature. */
    pub detail: String,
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
        let mut bytes = bytes.to_vec();
        bytes.push(0);
        unsafe { access(bytes.as_ptr().cast(), X_OK) == 0 }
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
 * Attribute only ENOENT/EACCES failures whose error path equals argv[0] after
 * independently ruling out the caller-owned cwd. `error` is the JSON object
 * projection of the original spawn rejection (`code`, optional `path`, and
 * `syscall` fields), matching the TypeScript unknown-error seam.
 *
 * The workdir is checked at classification time, not atomically with spawn;
 * concurrent path replacement may change attribution but cannot permit an
 * unconfined execution.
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
 * Rust `io::Error` spawn failures do not carry Node's `path` and `syscall`
 * fields. Once the workdir has been ruled out, `NotFound` and
 * `PermissionDenied` are the executable-resolution and execute-permission
 * evidence those fields establish on the TypeScript seam.
 */
pub fn is_runner_io_spawn_failure(
    error: &io::Error,
    runner_program: Option<&std::ffi::OsStr>,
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

fn stderr_lines(stderr: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in stderr.bytes().enumerate() {
        if byte != b'\n' {
            continue;
        }
        let mut end = index;
        if end > start && stderr.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        lines.push(&stderr[start..end]);
        start = index + 1;
    }
    lines.push(&stderr[start..]);
    lines
}

/**
 * Classify one settled process against the selected backend's structured
 * runner-failure rules. Each rule requires a nonzero exit, its optional
 * exit-code gate, and a fatal signature on one stderr line after exact
 * informational lines are excluded case-insensitively.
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
            .collect::<BTreeSet<_>>();
        // An empty or whitespace-only substring is not meaningful runner evidence.
        // Ignore it while keeping any valid signatures beside it active.
        let fatal_signatures = rule
            .fatal_signatures
            .iter()
            .filter(|signature| !javascript_trim(signature).is_empty())
            .map(|signature| signature.to_lowercase())
            .collect::<Vec<_>>();
        for line in stderr_lines(stderr) {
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
 * Match a non-zero exit against case-insensitive stderr signatures. Empty
 * signatures intentionally keep JavaScript's empty-substring behavior here;
 * only runner-failure classification filters them as insufficient evidence.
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
        let path = std::env::temp_dir().join(format!(
            "dsh-sandbox-diagnostics-{unique}-{}",
            NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn spawn_failure_attribution_requires_exact_executable_evidence_and_usable_cwd() {
        let cwd = std::env::current_dir().unwrap();
        let runner = temp_dir().join("runner with spaces");
        let runner = runner.to_string_lossy().into_owned();
        for code in ["EACCES", "ENOENT"] {
            let error = json!({
                "code": code,
                "syscall": format!("spawn {runner}"),
                "path": runner,
            });
            assert!(is_runner_spawn_failure(
                &error,
                Some(&runner),
                cwd.as_path()
            ));
        }
        for code in ["ENOEXEC", "ENOTDIR", "EPERM", "EMFILE", "ENOMEM"] {
            let error = json!({
                "code": code,
                "syscall": format!("spawn {runner}"),
                "path": runner,
            });
            assert!(!is_runner_spawn_failure(
                &error,
                Some(&runner),
                cwd.as_path()
            ));
        }
        let missing_workdir = temp_dir().join("missing-workdir");
        let error = json!({
            "code": "ENOENT",
            "syscall": format!("spawn {runner}"),
            "path": runner,
        });
        assert!(!is_runner_spawn_failure(
            &error,
            Some(&runner),
            &missing_workdir
        ));
        assert!(!is_runner_spawn_failure(&error, None, cwd.as_path()));
        assert!(!is_runner_spawn_failure(
            &Value::Null,
            Some(&runner),
            cwd.as_path()
        ));
    }

    #[test]
    fn spawn_failure_accepts_only_exact_path_and_syscall_combinations() {
        let cwd = std::env::current_dir().unwrap();
        let runner = "runner";
        for (syscall, path, expected) in [
            ("spawn", Some("runner"), true),
            ("spawn runner", Some("runner"), true),
            ("spawn runner", None, true),
            ("spawn other-runner", Some("runner"), false),
            ("spawn", Some("other-runner"), false),
            ("spawn", Some(""), false),
            ("open", Some("runner"), false),
        ] {
            let error = match path {
                Some(path) => json!({"code":"ENOENT","syscall":syscall,"path":path}),
                None => json!({"code":"ENOENT","syscall":syscall}),
            };
            assert_eq!(
                is_runner_spawn_failure(&error, Some(runner), cwd.as_path()),
                expected,
                "{error}"
            );
        }
    }

    #[test]
    fn runner_failure_rules_gate_exit_skip_informational_and_preserve_detail() {
        let notice = "landlock-run: partial enforcement (older Landlock ABI)";
        let fatal = "landlock-run: exec failed: No such file or directory";
        let rules = [RunnerFailureRule {
            allowed_exit_codes: Some(vec![125]),
            fatal_signatures: vec!["".into(), " ".into(), "landlock-run: ".into()],
            informational_lines: Some(vec![notice.into()]),
        }];
        assert!(classify_runner_failure(Some(1), fatal, &rules).is_none());
        assert!(classify_runner_failure(Some(125), notice, &rules).is_none());
        assert!(classify_runner_failure(Some(125), &notice.to_uppercase(), &rules).is_none());
        assert_eq!(
            classify_runner_failure(Some(125), &format!("{notice}\nchild\n{fatal}"), &rules),
            Some(RunnerFailureMatch {
                detail: fatal.into()
            })
        );
        assert_eq!(
            classify_runner_failure(Some(125), &format!("{notice}: extra detail"), &rules),
            Some(RunnerFailureMatch {
                detail: format!("{notice}: extra detail")
            })
        );
    }

    #[test]
    fn fatal_signature_blankness_uses_javascript_not_unicode_nel_trim() {
        let rules = [RunnerFailureRule {
            allowed_exit_codes: None,
            fatal_signatures: vec!["\u{0085}".into(), "fatal".into()],
            informational_lines: None,
        }];
        assert_eq!(
            classify_runner_failure(Some(1), "fatal", &rules),
            Some(RunnerFailureMatch {
                detail: "fatal".into()
            })
        );
        let blank_only = [RunnerFailureRule {
            allowed_exit_codes: None,
            fatal_signatures: vec!["\u{0085}".into()],
            informational_lines: None,
        }];
        assert!(classify_runner_failure(Some(1), "anything", &blank_only).is_none());
        assert_eq!(
            classify_runner_failure(Some(1), "prefix \u{0085} suffix", &blank_only),
            Some(RunnerFailureMatch {
                detail: "prefix \u{0085} suffix".into()
            })
        );
    }

    #[test]
    fn informational_line_matching_removes_cr_only_when_part_of_crlf() {
        let notice = "runner notice";
        let rules = [RunnerFailureRule {
            allowed_exit_codes: None,
            fatal_signatures: vec!["runner notice".into()],
            informational_lines: Some(vec![notice.into()]),
        }];
        assert!(classify_runner_failure(Some(1), "runner notice\r\n", &rules).is_none());
        assert_eq!(
            classify_runner_failure(Some(1), "runner notice\r", &rules),
            Some(RunnerFailureMatch {
                detail: "runner notice\r".into()
            })
        );
    }

    #[test]
    fn runner_failure_requires_failed_exit_and_matches_case_insensitively() {
        let rules = [RunnerFailureRule {
            allowed_exit_codes: None,
            fatal_signatures: vec!["runner failed".into()],
            informational_lines: None,
        }];
        assert!(classify_runner_failure(Some(0), "runner failed", &rules).is_none());
        assert!(classify_runner_failure(None, "runner failed", &rules).is_none());
        assert!(classify_runner_failure(Some(1), "ordinary", &rules).is_none());
        assert_eq!(
            classify_runner_failure(Some(1), "RUNNER FAILED: detail", &rules),
            Some(RunnerFailureMatch {
                detail: "RUNNER FAILED: detail".into()
            })
        );
    }

    #[test]
    fn denial_signatures_match_only_failed_exits_case_insensitively() {
        let signatures = ["permission denied"];
        assert!(!matches_signature(None, "Permission denied", &signatures));
        assert!(!matches_signature(
            Some(0),
            "Permission denied",
            &signatures
        ));
        assert!(matches_signature(Some(1), "PERMISSION DENIED", &signatures));
        assert!(!matches_signature(Some(1), "ordinary output", &signatures));
    }
}
