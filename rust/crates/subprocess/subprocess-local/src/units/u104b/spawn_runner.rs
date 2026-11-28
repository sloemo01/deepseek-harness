//! One-shot Linux exec bootstrap decisions and runner error mapping, ported
//! from `spawn-runner.ts`: the final-cwd PATH search preserving original argv,
//! the ENOEXEC `/bin/sh` retry, and the exact Node-shaped spawn error mapping
//! for both POSIX errno-style failures and Win32 process-creation codes.

use std::collections::BTreeMap;

use crate::units::u104a::runner_protocol::SerializedRunnerError;

/// Win32 process-creation error codes mapped onto Node spawn error codes.
/// Mirrors `WINDOWS_SPAWN_ERROR_CODES` exactly.
pub fn windows_spawn_error_code(win32_code: u32) -> &'static str {
    match win32_code {
        2 | 3 | 267 => "ENOENT",
        5 => "EPERM",
        193 => "EFTYPE",
        740 => "EACCES",
        _ => "UNKNOWN",
    }
}

/// Whether a mapped spawn code carries the failing path in Node's error shape.
pub fn node_spawn_detail_code(code: &str) -> bool {
    matches!(code, "EACCES" | "ENOENT")
}

/// `{ syscall } { code }` message with Node's detail fields.
pub fn node_spawn_error(syscall: &str, code: &str, path: Option<&str>) -> SerializedRunnerError {
    SerializedRunnerError {
        name: "Error".to_string(),
        message: format!("{syscall} {code}"),
        code: Some(code.to_string()),
        syscall: Some(syscall.to_string()),
        path: path.map(str::to_string),
    }
}

/// Map one launch failure onto its Node-shaped spawn error. Failures already
/// carrying a code pass through with Node's detail rules; Win32 creation
/// failures map through the promised subset only.
pub fn as_spawn_error(
    error: &LinuxExecError,
    program: &str,
    win32_code: Option<u32>,
) -> SerializedRunnerError {
    match win32_code {
        None => {
            let serialized = error.serialized();
            match &serialized.code {
                None => serialized,
                Some(code) => {
                    let syscall = format!("spawn {program}");
                    node_spawn_error(&syscall, code, Some(program))
                }
            }
        }
        Some(win32) => {
            let code = windows_spawn_error_code(win32);
            if node_spawn_detail_code(code) {
                node_spawn_error(&format!("spawn {program}"), code, Some(program))
            } else {
                node_spawn_error("spawn", code, None)
            }
        }
    }
}

/// The Node-shaped `spawn <program> ENOENT` failure for a PATH-search miss.
pub fn linux_path_not_found_error(program: &str) -> SerializedRunnerError {
    SerializedRunnerError {
        name: "Error".to_string(),
        message: format!("spawn {program} ENOENT"),
        code: Some("ENOENT".to_string()),
        syscall: Some(format!("spawn {program}")),
        path: Some(program.to_string()),
    }
}

/// The cancellation result published when terminate arrives before start.
pub fn windows_start_cancelled_error() -> SerializedRunnerError {
    SerializedRunnerError {
        name: "Error".to_string(),
        message: "subprocess target start was cancelled".to_string(),
        code: None,
        syscall: None,
        path: None,
    }
}

/// A failure raised by the injectable `execve` boundary. `code` carries the
/// errno-style name (`ENOENT`, `ENOEXEC`, …) when the failure is classifiable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxExecError {
    pub message: String,
    pub code: Option<String>,
}

impl LinuxExecError {
    pub fn serialized(&self) -> SerializedRunnerError {
        SerializedRunnerError {
            name: "Error".to_string(),
            message: self.message.clone(),
            code: self.code.clone(),
            syscall: None,
            path: None,
        }
    }
}

impl std::fmt::Display for LinuxExecError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for LinuxExecError {}

/// Injectable execve boundary: replacing the runner image never returns.
pub type Execve<'a> = dyn FnMut(
        &str,
        &[String],
        &BTreeMap<String, String>,
        Option<&str>,
        Option<&[u8]>,
    ) -> Result<std::convert::Infallible, LinuxExecError>
    + 'a;

fn exec_linux_file(
    file: &str,
    argv: &[String],
    env: &BTreeMap<String, String>,
    control: Option<&str>,
    pipe_fds: Option<&[u8]>,
    execve: &mut Execve<'_>,
) -> Result<std::convert::Infallible, LinuxExecError> {
    match execve(file, argv, env, control, pipe_fds) {
        Err(error) if error.code.as_deref() == Some("ENOEXEC") => {
            let mut shell_argv = vec!["/bin/sh".to_string(), file.to_string()];
            shell_argv.extend(argv.iter().skip(1).cloned());
            execve("/bin/sh", &shell_argv, env, control, pipe_fds)
        }
        result => result,
    }
}

/// Exec one Linux target with the exact final-cwd PATH search of the Node
/// bootstrap: relative PATH entries resolve against the post-chdir cwd, the
/// search stops on non-search errors, EACCES is deferred across the remaining
/// PATH entries, and an exhaustive miss raises `spawn <program> ENOENT`.
pub fn exec_linux_target(
    argv: &[String],
    cwd: &str,
    env: &BTreeMap<String, String>,
    control: Option<&str>,
    pipe_fds: Option<&[u8]>,
    execve: &mut Execve<'_>,
) -> Result<std::convert::Infallible, LinuxExecError> {
    let program = argv.first().cloned().unwrap_or_default();
    if program.contains('/') {
        return exec_linux_file(&program, argv, env, control, pipe_fds, execve);
    }
    let path = env
        .get("PATH")
        .map(String::as_str)
        .unwrap_or("/usr/bin:/bin");
    let mut permission_failure: Option<LinuxExecError> = None;
    for directory in path.split(':') {
        let root = if directory.starts_with('/') {
            directory.to_string()
        } else {
            format!(
                "{}{}{}",
                cwd,
                if cwd.ends_with('/') { "" } else { "/" },
                directory
            )
        };
        let candidate = format!(
            "{}{}{}",
            root,
            if root.ends_with('/') { "" } else { "/" },
            program
        );
        match exec_linux_file(&candidate, argv, env, control, pipe_fds, execve) {
            Err(error) => {
                let code = error.code.as_deref();
                if code == Some("EACCES") {
                    permission_failure.get_or_insert(error);
                    continue;
                }
                if matches!(code, Some("ENOENT") | Some("ENOTDIR")) {
                    continue;
                }
                return Err(error);
            }
            ok => return ok,
        }
    }
    Err(match permission_failure {
        Some(failure) => failure,
        None => {
            let serialized = linux_path_not_found_error(&program);
            LinuxExecError {
                message: serialized.message.clone(),
                code: serialized.code.clone(),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    type Calls = Arc<Mutex<Vec<(String, Vec<String>)>>>;

    fn recording_execve(
        codes: Vec<Option<&'static str>>,
    ) -> (
        impl FnMut(
            &str,
            &[String],
            &BTreeMap<String, String>,
            Option<&str>,
            Option<&[u8]>,
        ) -> Result<std::convert::Infallible, LinuxExecError>,
        Calls,
    ) {
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let seen = calls.clone();
        let mut index = 0usize;
        let closure = move |file: &str,
                            argv: &[String],
                            _env: &BTreeMap<String, String>,
                            _control: Option<&str>,
                            _fds: Option<&[u8]>| {
            seen.lock().unwrap().push((file.to_string(), argv.to_vec()));
            let code = codes.get(index).or_else(|| codes.last()).copied().flatten();
            index += 1;
            Err(LinuxExecError {
                message: format!("failure {code:?}"),
                code: code.map(str::to_string),
            })
        };
        (closure, calls)
    }

    #[test]
    fn uses_final_cwd_env_path_while_preserving_original_argv() {
        let (mut execve, calls) = recording_execve(vec![Some("ENOENT")]);
        let env = BTreeMap::from([("PATH".to_string(), "relative::/absolute".to_string())]);
        let argv = vec!["tool".to_string(), "literal arg".to_string()];
        let error =
            exec_linux_target(&argv, "/final/work", &env, None, None, &mut execve).unwrap_err();
        assert_eq!(error.code.as_deref(), Some("ENOENT"));
        let files: Vec<String> = calls
            .lock()
            .unwrap()
            .iter()
            .map(|(file, _)| file.clone())
            .collect();
        assert_eq!(
            files,
            vec![
                "/final/work/relative/tool",
                "/final/work/tool",
                "/absolute/tool"
            ]
        );
        assert_eq!(
            calls.lock().unwrap()[0].1,
            vec!["tool".to_string(), "literal arg".to_string()]
        );
    }

    #[test]
    fn resolves_relative_path_entries_from_the_cwd_after_chdir() {
        let (mut execve, calls) = recording_execve(vec![Some("ENOENT")]);
        let env = BTreeMap::from([("PATH".to_string(), "bin:".to_string())]);
        let argv = vec!["tool".to_string()];
        let _ = exec_linux_target(&argv, "/base/work", &env, None, None, &mut execve);
        let files: Vec<String> = calls
            .lock()
            .unwrap()
            .iter()
            .map(|(file, _)| file.clone())
            .collect();
        assert_eq!(files, vec!["/base/work/bin/tool", "/base/work/tool"]);

        let (mut root_execve, root_calls) = recording_execve(vec![Some("ENOENT")]);
        let env = BTreeMap::from([("PATH".to_string(), String::new())]);
        let _ = exec_linux_target(&argv, "/", &env, None, None, &mut root_execve);
        let files: Vec<String> = root_calls
            .lock()
            .unwrap()
            .iter()
            .map(|(file, _)| file.clone())
            .collect();
        assert_eq!(files, vec!["/tool"]);
    }

    #[test]
    fn retries_enoexec_through_bin_sh() {
        let (mut execve, calls) = recording_execve(vec![Some("ENOEXEC"), Some("EIO")]);
        let env = BTreeMap::from([("PATH".to_string(), "bin".to_string())]);
        let argv = vec!["tool".to_string(), "literal arg".to_string()];
        let error =
            exec_linux_target(&argv, "/work", &env, Some("pipe"), None, &mut execve).unwrap_err();
        assert_eq!(error.code.as_deref(), Some("EIO"));
        let recorded = calls.lock().unwrap().clone();
        assert_eq!(
            recorded,
            vec![
                (
                    "/work/bin/tool".to_string(),
                    vec!["tool".to_string(), "literal arg".to_string()]
                ),
                (
                    "/bin/sh".to_string(),
                    vec![
                        "/bin/sh".to_string(),
                        "/work/bin/tool".to_string(),
                        "literal arg".to_string()
                    ]
                ),
            ]
        );
    }

    #[test]
    fn uses_default_path_and_stops_on_non_search_errors() {
        let (mut execve, calls) = recording_execve(vec![Some("EACCES")]);
        let argv = vec!["tool".to_string()];
        let error = exec_linux_target(&argv, "/work", &BTreeMap::new(), None, None, &mut execve)
            .unwrap_err();
        assert_eq!(error.code.as_deref(), Some("EACCES"));
        let files: Vec<String> = calls
            .lock()
            .unwrap()
            .iter()
            .map(|(file, _)| file.clone())
            .collect();
        assert_eq!(files, vec!["/usr/bin/tool", "/bin/tool"]);

        let (mut fatal, fatal_calls) = recording_execve(vec![Some("EIO")]);
        let argv = vec!["./tool".to_string()];
        let _ = exec_linux_target(&argv, "/work", &BTreeMap::new(), None, None, &mut fatal);
        assert_eq!(fatal_calls.lock().unwrap().len(), 1);

        let (mut mixed, _) = recording_execve(vec![Some("ENOTDIR"), Some("EIO")]);
        let argv = vec!["tool".to_string()];
        let error = exec_linux_target(&argv, "/work", &BTreeMap::new(), None, None, &mut mixed)
            .unwrap_err();
        assert_eq!(error.code.as_deref(), Some("EIO"));
    }

    #[test]
    fn exhaustive_miss_is_node_shaped_enoent() {
        let (mut execve, _) = recording_execve(vec![Some("ENOENT")]);
        let argv = vec!["missing".to_string()];
        let error = exec_linux_target(&argv, "/work", &BTreeMap::new(), None, None, &mut execve)
            .unwrap_err();
        let serialized = linux_path_not_found_error("missing");
        assert_eq!(error.message, serialized.message);
        assert_eq!(error.code, serialized.code);
        assert_eq!(serialized.syscall.as_deref(), Some("spawn missing"));
        assert_eq!(serialized.path.as_deref(), Some("missing"));
    }

    #[test]
    fn maps_only_the_promised_win32_process_creation_error_subset() {
        assert_eq!(windows_spawn_error_code(2), "ENOENT");
        assert_eq!(windows_spawn_error_code(3), "ENOENT");
        assert_eq!(windows_spawn_error_code(267), "ENOENT");
        assert_eq!(windows_spawn_error_code(5), "EPERM");
        assert_eq!(windows_spawn_error_code(193), "EFTYPE");
        assert_eq!(windows_spawn_error_code(740), "EACCES");
        assert_eq!(windows_spawn_error_code(999), "UNKNOWN");

        let failure = LinuxExecError {
            message: "ignored".to_string(),
            code: None,
        };
        let enoent = as_spawn_error(&failure, "tool", Some(2));
        assert_eq!(enoent.message, "spawn tool ENOENT");
        assert_eq!(enoent.code.as_deref(), Some("ENOENT"));
        assert_eq!(enoent.syscall.as_deref(), Some("spawn tool"));
        assert_eq!(enoent.path.as_deref(), Some("tool"));

        let eftype = as_spawn_error(&failure, "tool", Some(193));
        assert_eq!(eftype.message, "spawn EFTYPE");
        assert_eq!(eftype.syscall.as_deref(), Some("spawn"));
        assert_eq!(eftype.path, None);

        let eperm = as_spawn_error(&failure, "tool", Some(5));
        assert_eq!(eperm.message, "spawn EPERM");
        assert_eq!(eperm.path, None);

        let coded = LinuxExecError {
            message: "spawn tool ENOENT".to_string(),
            code: Some("ENOENT".to_string()),
        };
        let posix = as_spawn_error(&coded, "tool", None);
        assert_eq!(posix.code.as_deref(), Some("ENOENT"));
        assert_eq!(posix.syscall.as_deref(), Some("spawn tool"));
        assert_eq!(posix.path.as_deref(), Some("tool"));

        let plain = LinuxExecError {
            message: "unclassified failure".to_string(),
            code: None,
        };
        let passthrough = as_spawn_error(&plain, "tool", None);
        assert_eq!(passthrough.message, "unclassified failure");
        assert_eq!(passthrough.code, None);
    }
}
