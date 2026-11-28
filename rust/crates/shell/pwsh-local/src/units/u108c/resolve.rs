use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Environment map used by the pure executable-resolution functions. Keys are
/// the exact names used on Windows: `ProgramFiles`, `SystemRoot`, and `PATH`.
pub type ProcessEnvironment = BTreeMap<String, String>;

fn join_windows_candidate(root: &str, segments: &[&str]) -> PathBuf {
    let mut path = PathBuf::from(root);
    for segment in segments {
        path.push(segment);
    }
    path
}

fn strip_path_entry_quotes(entry: &str) -> &str {
    let trimmed = entry.trim();
    let without_leading = trimmed.strip_prefix('"').unwrap_or(trimmed);
    without_leading.strip_suffix('"').unwrap_or(without_leading)
}

/// Well-known Windows PowerShell install locations plus PATH entries, newest
/// first. This intentionally mirrors Node's host-platform `path.join` use in
/// the TypeScript oracle: resolution is a pure function of `env`, while path
/// separators remain those of the host running the probe.
pub fn candidate_pwsh_paths(env: &ProcessEnvironment) -> Vec<PathBuf> {
    let program_files = env
        .get("ProgramFiles")
        .map_or(r"C:\Program Files", String::as_str);
    let system_root = env.get("SystemRoot").map_or(r"C:\Windows", String::as_str);
    let mut candidates = vec![join_windows_candidate(
        program_files,
        &["PowerShell", "7", "pwsh.exe"],
    )];
    for entry in env.get("PATH").map_or("", String::as_str).split(';') {
        let trimmed = strip_path_entry_quotes(entry);
        if trimmed.is_empty() {
            continue;
        }
        candidates.push(Path::new(trimmed).join("pwsh.exe"));
    }
    candidates.push(join_windows_candidate(
        system_root,
        &["System32", "WindowsPowerShell", "v1.0", "powershell.exe"],
    ));
    candidates
}

/// Whether a candidate can be spawned. `symlink_metadata` is the Rust lstat
/// equivalent: a Microsoft Store execution alias may be link-shaped even when
/// its target cannot be stat-ed, and either links or plain files are accepted.
fn candidate_exists(candidate: &Path) -> bool {
    candidate
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_file() || metadata.is_symlink())
}

/// Resolve the pwsh executable. A non-empty configured path is trusted
/// verbatim; on `win32` the first existing candidate wins, and every other
/// case falls back to bare `pwsh` for PATH resolution.
pub fn resolve_pwsh_path(
    configured: Option<&str>,
    env: &ProcessEnvironment,
    platform: &str,
) -> String {
    if let Some(configured) = configured.filter(|value| !value.is_empty()) {
        return configured.to_string();
    }
    if platform == "win32" {
        for candidate in candidate_pwsh_paths(env) {
            if candidate_exists(&candidate) {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    "pwsh".to_string()
}

pub fn current_process_environment() -> ProcessEnvironment {
    std::env::vars_os()
        .map(|(key, value)| {
            (
                key.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

pub const fn current_platform() -> &'static str {
    #[cfg(windows)]
    {
        "win32"
    }
    #[cfg(not(windows))]
    {
        if cfg!(target_os = "macos") {
            "darwin"
        } else if cfg!(target_os = "linux") {
            "linux"
        } else {
            "other"
        }
    }
}

pub fn resolve_current_pwsh_path(configured: Option<&str>) -> String {
    resolve_pwsh_path(
        configured,
        &current_process_environment(),
        current_platform(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn env(entries: &[(&str, &str)]) -> ProcessEnvironment {
        entries
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect()
    }

    #[test]
    fn candidates_use_stable_roots_strip_path_quotes_and_skip_empty_entries() {
        assert_eq!(
            candidate_pwsh_paths(&ProcessEnvironment::new()),
            vec![
                join_windows_candidate(r"C:\Program Files", &["PowerShell", "7", "pwsh.exe"]),
                join_windows_candidate(
                    r"C:\Windows",
                    &["System32", "WindowsPowerShell", "v1.0", "powershell.exe"]
                ),
            ]
        );
        assert_eq!(
            candidate_pwsh_paths(&env(&[
                ("ProgramFiles", r"P:\Program Files"),
                ("SystemRoot", r"S:\Windows"),
                ("PATH", r#";"Q:\quoted store";;"#),
            ])),
            vec![
                join_windows_candidate(r"P:\Program Files", &["PowerShell", "7", "pwsh.exe"]),
                Path::new(r"Q:\quoted store").join("pwsh.exe"),
                join_windows_candidate(
                    r"S:\Windows",
                    &["System32", "WindowsPowerShell", "v1.0", "powershell.exe"]
                ),
            ]
        );
    }

    #[test]
    fn resolution_trusts_explicit_paths_and_only_probes_on_win32() {
        assert_eq!(
            resolve_pwsh_path(
                Some(r"C:\custom\pwsh.exe"),
                &ProcessEnvironment::new(),
                "linux"
            ),
            r"C:\custom\pwsh.exe"
        );
        assert_eq!(
            resolve_pwsh_path(
                None,
                &env(&[("ProgramFiles", r"P:\Program Files")]),
                "linux"
            ),
            "pwsh"
        );
        assert_eq!(
            resolve_pwsh_path(
                Some(""),
                &env(&[
                    ("PATH", "P:\\Store"),
                    ("ProgramFiles", "P:\\missing"),
                    ("SystemRoot", "S:\\missing"),
                ]),
                "win32"
            ),
            "pwsh"
        );
    }

    #[test]
    fn resolution_accepts_files_and_links_but_not_directories() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "dsh-pwsh-resolve-test-{}-{unique}",
            std::process::id()
        ));
        let store = root.join("store");
        fs::create_dir_all(&store).unwrap();
        let executable = store.join("pwsh.exe");
        fs::write(&executable, b"").unwrap();
        let environment = env(&[
            ("ProgramFiles", root.join("missing").to_str().unwrap()),
            ("PATH", store.to_str().unwrap()),
            ("SystemRoot", root.join("no-windows").to_str().unwrap()),
        ]);
        assert_eq!(
            resolve_pwsh_path(None, &environment, "win32"),
            executable.to_string_lossy()
        );
        fs::remove_file(&executable).unwrap();
        fs::create_dir(&executable).unwrap();
        assert_eq!(resolve_pwsh_path(None, &environment, "win32"), "pwsh");
        let _ = fs::remove_dir_all(root);
    }
}
