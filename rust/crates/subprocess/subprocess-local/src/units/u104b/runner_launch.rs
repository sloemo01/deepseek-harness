//! Parent-side invocation and bootstrap state for the private native runner.
//! Ported from `runner-launch.ts`: the bootstrap-safe runner environment, the
//! private argv delimiter, the runner stdio layout, the libuv/Node Windows
//! executable search order, and Node-baseline NUL validation of target state.

use std::collections::BTreeMap;
use std::path::Path;

use super::spawn::{StdinMode, StdioSpec};
use crate::units::u104a::child_env;

/// The one private environment variable consumed before target state is restored.
pub const SUBPROCESS_RUNNER_ENV: &str = "DSH_SUBPROCESS_RUNNER";

/// Sentinel used by the packaged bootstrap for the Windows IPC runner.
pub const WINDOWS_RUNNER_SELECTION: &str = "windows";

/// Environment prefixes stripped from the runner bootstrap environment.
pub const RUNNER_CONTROL_ENV_PREFIXES: [&str; 2] = ["NODE_", "TSX_"];

/// The control fd index inside the spawned child (`SUBPROCESS_CONTROL_FD`).
pub const SUBPROCESS_CONTROL_FD: usize = 7;

/// Non-empty command tuple used to launch the private runner entry.
pub type RunnerInvocation = Vec<String>;

/// One entry in the runner child stdio layout. Numeric entries are inherited
/// parent file descriptors (Windows target carriers); the rest mirror Node's
/// `StdioOptions` vocabulary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunnerStdioEntry {
    Ignore,
    Pipe,
    Inherit,
    Ipc,
    Overlapped,
    Fd(u32),
}

fn stdin_entry(mode: &StdinMode) -> RunnerStdioEntry {
    match mode {
        StdinMode::Ignore => RunnerStdioEntry::Ignore,
        _ => RunnerStdioEntry::Pipe,
    }
}

fn output_entry(inherit: bool) -> RunnerStdioEntry {
    if inherit {
        RunnerStdioEntry::Inherit
    } else {
        RunnerStdioEntry::Pipe
    }
}

/// Build direct Linux target stdio, or isolated Windows runner stdio with IPC
/// on fd 3 and target carriers on fd 4 through fd 6; optional control uses fd 7.
///
/// `stdio` carries the exact target dispositions; `ipc` selects the isolated
/// Windows runner layout; `stdin_carrier` is the runner fd 4 carrier (Windows
/// ignore passes an opened null-device fd).
pub fn runner_stdio(
    stdio: &StdioSpec,
    ipc: bool,
    stdin_carrier: Option<u32>,
) -> Vec<RunnerStdioEntry> {
    if !ipc {
        let mut target = vec![
            stdin_entry(&stdio.stdin),
            output_entry(stdio.stdout_inherit()),
            output_entry(stdio.stderr_inherit()),
        ];
        if stdio.control {
            while target.len() < SUBPROCESS_CONTROL_FD {
                target.push(RunnerStdioEntry::Ignore);
            }
            target.push(RunnerStdioEntry::Overlapped);
        }
        return target;
    }
    let mut runner = vec![
        RunnerStdioEntry::Ignore,
        RunnerStdioEntry::Ignore,
        RunnerStdioEntry::Ignore,
        RunnerStdioEntry::Ipc,
        match stdin_carrier {
            Some(fd) => RunnerStdioEntry::Fd(fd),
            None => RunnerStdioEntry::Pipe,
        },
        if stdio.stdout_inherit() {
            RunnerStdioEntry::Fd(1)
        } else {
            RunnerStdioEntry::Pipe
        },
        if stdio.stderr_inherit() {
            RunnerStdioEntry::Fd(2)
        } else {
            RunnerStdioEntry::Pipe
        },
    ];
    if stdio.control {
        runner.push(RunnerStdioEntry::Overlapped);
    }
    runner
}

/// Check the concrete runner executable and entry paths without executing a
/// probe mode. Non-absolute entries are PATH lookups and check out vacuously,
/// exactly like the Node contract.
pub fn runner_invocation_available(invocation: &[String]) -> bool {
    let Some(executable) = invocation.first() else {
        return false;
    };
    if !path_accessible(executable, true) {
        return false;
    }
    if let Some(entry) = invocation.last()
        && entry != executable
    {
        return path_accessible(entry, false);
    }
    true
}

#[cfg(unix)]
fn path_accessible(path: &str, execute: bool) -> bool {
    if !Path::new(path).is_absolute() {
        return true;
    }
    use rustix::fs::{Access, access};
    let mode = if execute {
        Access::EXEC_OK
    } else {
        Access::READ_OK
    };
    access(path, mode).is_ok()
}

#[cfg(not(unix))]
fn path_accessible(path: &str, _execute: bool) -> bool {
    if !Path::new(path).is_absolute() {
        return true;
    }
    Path::new(path).exists()
}

/// Build the bootstrap-safe environment; target overrides arrive through
/// request/IPC. Ambient `NODE_*` and `TSX_*` controls are stripped
/// case-insensitively; a source-form `.ts` runner entry reinstates exactly
/// `TSX_TSCONFIG_PATH` pointing at the workspace tsconfig.
pub fn runner_environment(
    selection: &str,
    invocation: Option<&RunnerInvocation>,
    tsconfig_path: Option<&str>,
) -> BTreeMap<String, String> {
    let entry = invocation.and_then(|parts| parts.last());
    let mut env: BTreeMap<String, String> =
        child_env(std::iter::empty::<(String, String)>(), cfg!(windows))
            .into_iter()
            .collect();
    env.retain(|name, _| {
        let normalized = name.to_uppercase();
        !RUNNER_CONTROL_ENV_PREFIXES
            .iter()
            .any(|prefix| normalized.starts_with(prefix))
    });
    env.insert(SUBPROCESS_RUNNER_ENV.to_string(), selection.to_string());
    env.insert("SYSTEMD_LOG_TARGET".to_string(), "null".to_string());
    if entry.is_some_and(|entry| entry.ends_with(".ts"))
        && let Some(path) = tsconfig_path
    {
        env.insert("TSX_TSCONFIG_PATH".to_string(), path.to_string());
    }
    env
}

/// Read and delete the private selector before importing or restoring target state.
pub fn consume_runner_selection(env: &mut BTreeMap<String, String>) -> Option<String> {
    env.remove(SUBPROCESS_RUNNER_ENV)
}

/// Require the private argv delimiter and at least one target argv entry.
pub fn parse_runner_target_argv(argv: &[String]) -> Result<Vec<String>, String> {
    if argv.first().map(String::as_str) != Some("--") || argv.len() < 2 {
        return Err(
            "subprocess runner requires target argv after a private -- delimiter".to_string(),
        );
    }
    Ok(argv[1..].to_vec())
}

/// Case-insensitive lookup of one Windows environment value, scanning keys in
/// sorted order exactly like the Node implementation.
fn windows_environment_value<'a>(env: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    // BTreeMap iteration order is sorted key order, matching the Node scan.
    for (key, value) in env {
        if key.to_uppercase() == name {
            return Some(value.as_str());
        }
    }
    None
}

/// Whether a concrete candidate exists and is not a directory. Symlinks are
/// followed first; a dangling symlink still counts when it is a link.
pub fn executable_candidate_exists(candidate: &str) -> bool {
    let path = Path::new(candidate);
    if path.exists() {
        return !path.is_dir();
    }
    path.symlink_metadata()
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
}

/// Split a Windows PATH value on unquoted semicolons. Quoted entries may
/// contain semicolons; empty entries contribute nothing.
pub fn windows_path_directories(path: &str) -> Vec<String> {
    let chars: Vec<char> = path.chars().collect();
    let byte_index =
        |char_index: usize| -> usize { chars[..char_index].iter().map(|c| c.len_utf8()).sum() };
    let mut directories = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        if chars[start] == ';' {
            start += 1;
            continue;
        }
        let quote = chars[start];
        let quoted = quote == '"' || quote == '\'';
        let quote_end = if quoted {
            chars[start + 1..]
                .iter()
                .position(|c| *c == quote)
                .map(|position| position + start + 1)
                .map(|position| position as isize)
                .unwrap_or(-1)
        } else {
            -1
        };
        let search_from = if quoted {
            if quote_end < 0 {
                chars.len()
            } else {
                quote_end as usize
            }
        } else {
            start
        };
        let separator = chars[search_from..]
            .iter()
            .position(|c| *c == ';')
            .map(|position| position + search_from);
        let end = separator.unwrap_or(chars.len());
        let mut directory = path[byte_index(start)..byte_index(end)].to_string();
        if directory.starts_with('"') || directory.starts_with('\'') {
            directory = directory.chars().skip(1).collect();
        }
        if directory.ends_with('"') || directory.ends_with('\'') {
            directory.pop();
        }
        if !directory.is_empty() {
            directories.push(directory);
        }
        start = end + 1;
    }
    directories
}

/// Index of the first character of the file name inside a Windows command path.
pub fn windows_file_name_start(command: &str) -> usize {
    let chars: Vec<char> = command.chars().collect();
    let mut start = chars.len();
    while start > 0 && !matches!(chars[start - 1], '\\' | '/' | ':') {
        start -= 1;
    }
    chars[..start].iter().map(|c| c.len_utf8()).sum()
}

fn is_slash(c: char) -> bool {
    c == '\\' || c == '/'
}

fn append_windows_path(base: &str, part: &str) -> String {
    if base.is_empty() || part.is_empty() {
        return format!("{base}{part}");
    }
    if base.ends_with(['\\', '/', ':']) {
        format!("{base}{part}")
    } else {
        format!("{base}\\{part}")
    }
}

/// Join one PATH-search root and a name against the target cwd with libuv
/// search-path semantics: UNC and drive-absolute roots ignore the cwd,
/// drive-relative roots resolve against the cwd only on the same drive.
pub fn windows_search_path_join(directory: &str, name: &str, cwd: &str) -> String {
    let dchars: Vec<char> = directory.chars().collect();
    let mut prefix = cwd.to_string();
    let mut adjusted = directory.to_string();
    if dchars.len() > 2 && is_slash(dchars[0]) && is_slash(dchars[1]) {
        prefix.clear();
    } else if !dchars.is_empty() && is_slash(dchars[0]) {
        prefix = cwd.chars().take(2).collect();
    } else if dchars.len() >= 2 && dchars[1] == ':' && (dchars.len() < 3 || !is_slash(dchars[2])) {
        let cwd_drive: String = cwd.chars().take(2).collect();
        let dir_drive: String = dchars.iter().take(2).collect();
        if cwd_drive.len() < 2 || cwd_drive.to_lowercase() != dir_drive.to_lowercase() {
            prefix.clear();
        } else {
            adjusted = dchars[2..].iter().collect();
        }
    } else if dchars.len() > 2 && dchars[1] == ':' {
        prefix.clear();
    }
    append_windows_path(&append_windows_path(&prefix, &adjusted), name)
}

/// Candidate executable names tried for one search base, in libuv order: the
/// verbatim command only when the name already carries an interior extension,
/// then `.com` and `.exe` (a trailing dot suppresses the added separator).
pub fn windows_executable_names(command: &str, name: &str) -> Vec<String> {
    let dot = name.find('.');
    let has_extension = dot.is_some_and(|dot| dot < name.len() - 1);
    let separator = if name.ends_with('.') { "" } else { "." };
    let mut names = Vec::new();
    if has_extension {
        names.push(command.to_string());
    }
    names.push(format!("{command}{separator}com"));
    names.push(format!("{command}{separator}exe"));
    names
}

/// Resolve the executable path with libuv/Node Windows spawn search order.
/// `exists` probes one concrete candidate; `current_env` supplies the PATH
/// fallback and the `NoDefaultCurrentDirectoryInExePath` cwd-search opt-out.
pub fn resolve_windows_executable(
    command: &str,
    cwd: &str,
    env: &BTreeMap<String, String>,
    exists: impl Fn(&str) -> bool,
    current_env: &BTreeMap<String, String>,
) -> Option<String> {
    let name_start = windows_file_name_start(command);
    let directory = &command[..name_start];
    let name = &command[name_start..];
    let has_path = name_start != 0;
    let mut roots: Vec<String> = Vec::new();
    if has_path {
        roots.push(directory.to_string());
    } else {
        if windows_environment_value(current_env, "NODEFAULTCURRENTDIRECTORYINEXEPATH").is_none() {
            roots.push(String::new());
        }
        let path = windows_environment_value(env, "PATH")
            .or_else(|| windows_environment_value(current_env, "PATH"))
            .unwrap_or("");
        roots.extend(windows_path_directories(path));
    }
    for root in &roots {
        let base = windows_search_path_join(root, name, cwd);
        for candidate in windows_executable_names(&base, name) {
            if exists(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// The Node `ERR_INVALID_ARG_VALUE` TypeError shape for NUL-containing input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NullByteError {
    pub message: String,
}

impl NullByteError {
    /// The error name Node publishes on `error.name`.
    pub fn name(&self) -> &'static str {
        "TypeError"
    }

    /// The error code Node publishes on `error.code`.
    pub fn code(&self) -> &'static str {
        "ERR_INVALID_ARG_VALUE"
    }
}

impl std::fmt::Display for NullByteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for NullByteError {}

fn validate_no_null_byte(property: &str, value: &str, argument: bool) -> Result<(), NullByteError> {
    if !value.contains('\0') {
        return Ok(());
    }
    let subject = if argument {
        format!("The argument '{property}'")
    } else {
        format!("The property '{property}'")
    };
    Err(NullByteError {
        message: format!("{subject} must be a string without null bytes. Received {value:?}"),
    })
}

/// Materialize and synchronously validate the final target environment:
/// argv entries, the cwd, and every environment key/value must be free of
/// NUL bytes, named exactly as Node's own validation names them.
pub fn target_environment(
    argv: &[String],
    cwd: &str,
    env: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, NullByteError> {
    for (index, value) in argv.iter().enumerate() {
        let property = if index == 0 {
            "file".to_string()
        } else {
            format!("args[{}]", index - 1)
        };
        validate_no_null_byte(&property, value, true)?;
    }
    validate_no_null_byte("options.cwd", cwd, false)?;
    for (key, value) in env {
        validate_no_null_byte(&format!("options.env['{key}']"), key, false)?;
        validate_no_null_byte(&format!("options.env['{key}']"), value, false)?;
    }
    Ok(env.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_map(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn windows_path_directories_honor_quoting_and_empty_entries() {
        assert_eq!(
            windows_path_directories(r#"relative;"C:\semi;colon";"C:\tools\git\bin";C:\later"#),
            vec![
                "relative",
                r"C:\semi;colon",
                r"C:\tools\git\bin",
                r"C:\later"
            ]
        );
        assert_eq!(windows_path_directories(r";;C:\bin"), vec![r"C:\bin"]);
        assert_eq!(windows_path_directories(r#""";C:\bin"#), vec![r"C:\bin"]);
        assert_eq!(
            windows_path_directories("\"unterminated"),
            vec!["unterminated"]
        );
    }

    #[test]
    fn resolves_windows_executables_with_target_cwd_and_path_search_semantics() {
        use std::sync::Mutex;
        let probed = Mutex::new(Vec::new());
        let exists = |candidate: &str| -> bool {
            probed.lock().unwrap().push(candidate.to_string());
            candidate == r"C:\tools\git\bin\bash.exe"
        };
        assert_eq!(
            resolve_windows_executable(
                "bash",
                r"C:\target",
                &env_map(&[(
                    "Path",
                    r#"relative;"C:\semi;colon";"C:\tools\git\bin";C:\later"#
                )]),
                &exists,
                &BTreeMap::new(),
            ),
            Some(r"C:\tools\git\bin\bash.exe".to_string())
        );
        assert_eq!(
            *probed.lock().unwrap(),
            vec![
                r"C:\target\bash.com",
                r"C:\target\bash.exe",
                r"C:\target\relative\bash.com",
                r"C:\target\relative\bash.exe",
                r"C:\semi;colon\bash.com",
                r"C:\semi;colon\bash.exe",
                r"C:\tools\git\bin\bash.com",
                r"C:\tools\git\bin\bash.exe",
            ]
        );

        assert_eq!(
            resolve_windows_executable(
                "local.exe",
                r"C:\target",
                &BTreeMap::new(),
                |candidate| candidate == r"C:\target\local.exe",
                &BTreeMap::new(),
            ),
            Some(r"C:\target\local.exe".to_string())
        );
        assert_eq!(
            resolve_windows_executable(
                "tool",
                r"C:\target",
                &env_map(&[("PATH", r"C:\bin")]),
                |candidate| candidate == r"C:\bin\tool.com",
                &env_map(&[("NoDefaultCurrentDirectoryInExePath", "1")]),
            ),
            Some(r"C:\bin\tool.com".to_string())
        );
        assert_eq!(
            resolve_windows_executable(
                "tool",
                r"C:\target",
                &env_map(&[("PATH", "D:relative")]),
                |candidate| candidate == r"D:relative\tool.exe",
                &BTreeMap::new(),
            ),
            Some(r"D:relative\tool.exe".to_string())
        );
        assert_eq!(
            resolve_windows_executable(
                "tool.",
                r"C:\target",
                &BTreeMap::new(),
                |candidate| candidate == r"C:\target\tool.exe",
                &BTreeMap::new(),
            ),
            Some(r"C:\target\tool.exe".to_string())
        );
        assert_eq!(
            resolve_windows_executable(
                r".\missing",
                r"C:\target",
                &BTreeMap::new(),
                |_| false,
                &BTreeMap::new()
            ),
            None
        );
        assert_eq!(
            resolve_windows_executable(
                "tool",
                r"C:\target",
                &env_map(&[("PATH", r";;C:\bin")]),
                |candidate| candidate == r"C:\bin\tool.exe",
                &BTreeMap::new(),
            ),
            Some(r"C:\bin\tool.exe".to_string())
        );
        assert_eq!(
            resolve_windows_executable(
                "tool",
                r"C:\target",
                &env_map(&[("PATH", r#""";C:\bin"#)]),
                |candidate| candidate == r"C:\bin\tool.exe",
                &BTreeMap::new(),
            ),
            Some(r"C:\bin\tool.exe".to_string())
        );
        assert_eq!(
            resolve_windows_executable(
                "tool",
                r"C:\target",
                &env_map(&[("PATH", "\"unterminated")]),
                |candidate| candidate == r"C:\target\unterminated\tool.exe",
                &BTreeMap::new(),
            ),
            Some(r"C:\target\unterminated\tool.exe".to_string())
        );
        assert_eq!(
            resolve_windows_executable(
                r"\\server\share\tool",
                r"C:\target",
                &BTreeMap::new(),
                |candidate| candidate == r"\\server\share\tool.exe",
                &BTreeMap::new(),
            ),
            Some(r"\\server\share\tool.exe".to_string())
        );
        assert_eq!(
            resolve_windows_executable(
                r"\tools\tool",
                r"C:\target",
                &BTreeMap::new(),
                |candidate| candidate == r"C:\tools\tool.exe",
                &BTreeMap::new(),
            ),
            Some(r"C:\tools\tool.exe".to_string())
        );
        assert_eq!(
            resolve_windows_executable(
                r"C:tools\tool",
                r"C:\target",
                &BTreeMap::new(),
                |candidate| candidate == r"C:\target\tools\tool.exe",
                &BTreeMap::new(),
            ),
            Some(r"C:\target\tools\tool.exe".to_string())
        );
        let no_search = env_map(&[("NoDefaultCurrentDirectoryInExePath", "1")]);
        assert_eq!(
            resolve_windows_executable(
                "missing",
                r"C:\target",
                &BTreeMap::new(),
                |_| false,
                &no_search
            ),
            None
        );
        assert_eq!(
            resolve_windows_executable(
                "missing.cmd",
                r"C:\target",
                &BTreeMap::new(),
                |_| false,
                &no_search
            ),
            None
        );
    }

    #[test]
    fn parse_runner_target_argv_requires_private_delimiter() {
        assert_eq!(
            parse_runner_target_argv(&["--".into(), "node".into(), "a".into()]).unwrap(),
            vec!["node", "a"]
        );
        assert!(
            parse_runner_target_argv(&["node".into()])
                .unwrap_err()
                .contains("private -- delimiter")
        );
    }

    #[test]
    fn runner_stdio_matches_node_layouts() {
        let stdio = StdioSpec {
            stdin: StdinMode::Pipe,
            stdout_inherit: false,
            stderr_inherit: true,
            control: false,
        };
        assert_eq!(
            runner_stdio(&stdio, false, None),
            vec![
                RunnerStdioEntry::Pipe,
                RunnerStdioEntry::Pipe,
                RunnerStdioEntry::Inherit
            ]
        );
        let controlled = StdioSpec {
            control: true,
            ..stdio.clone()
        };
        assert_eq!(
            runner_stdio(&controlled, false, None),
            vec![
                RunnerStdioEntry::Pipe,
                RunnerStdioEntry::Pipe,
                RunnerStdioEntry::Inherit,
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Overlapped,
            ]
        );
        assert_eq!(
            runner_stdio(&controlled, true, None),
            vec![
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Ipc,
                RunnerStdioEntry::Pipe,
                RunnerStdioEntry::Pipe,
                RunnerStdioEntry::Fd(2),
                RunnerStdioEntry::Overlapped,
            ]
        );
        let plain = StdioSpec {
            stdin: StdinMode::Pipe,
            stdout_inherit: false,
            stderr_inherit: true,
            control: false,
        };
        assert_eq!(
            runner_stdio(&plain, true, None),
            vec![
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Ipc,
                RunnerStdioEntry::Pipe,
                RunnerStdioEntry::Pipe,
                RunnerStdioEntry::Fd(2),
            ]
        );
        let ignored = StdioSpec {
            stdin: StdinMode::Ignore,
            stdout_inherit: true,
            stderr_inherit: false,
            control: false,
        };
        assert_eq!(
            runner_stdio(&ignored, false, None),
            vec![
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Inherit,
                RunnerStdioEntry::Pipe
            ]
        );
        assert_eq!(
            runner_stdio(&ignored, true, Some(17)),
            vec![
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Ignore,
                RunnerStdioEntry::Ipc,
                RunnerStdioEntry::Fd(17),
                RunnerStdioEntry::Fd(1),
                RunnerStdioEntry::Pipe,
            ]
        );
    }

    #[test]
    fn target_environment_validates_every_nul_location() {
        let argv = vec!["node".to_string(), "a".to_string()];
        let env = env_map(&[("EXPLICIT", "yes")]);
        assert_eq!(
            target_environment(&argv, "/tmp", &env)
                .unwrap()
                .get("EXPLICIT"),
            Some(&"yes".to_string())
        );
        for (argv, cwd, env) in [
            (vec!["node\0".to_string()], "/tmp", env.clone()),
            (
                vec!["node".to_string(), "a\0".to_string()],
                "/tmp",
                env.clone(),
            ),
            (argv.clone(), "bad\0cwd", env.clone()),
            (argv.clone(), "/tmp", env_map(&[("BAD\0KEY", "x")])),
            (argv.clone(), "/tmp", env_map(&[("BAD", "x\0")])),
        ] {
            let error = target_environment(&argv, cwd, &env).unwrap_err();
            assert_eq!(error.name(), "TypeError");
            assert_eq!(error.code(), "ERR_INVALID_ARG_VALUE");
        }
    }

    #[test]
    fn runner_invocation_availability_checks_absolute_paths() {
        assert!(runner_invocation_available(&["node".to_string()]));
        assert!(runner_invocation_available(&[
            "node".to_string(),
            "runner.js".to_string()
        ]));
        assert!(!runner_invocation_available(&[
            "/definitely/missing-dsh-runner".to_string()
        ]));
    }

    #[test]
    fn consume_runner_selection_reads_and_deletes() {
        let mut env = BTreeMap::new();
        assert_eq!(consume_runner_selection(&mut env), None);
        env.insert(
            SUBPROCESS_RUNNER_ENV.to_string(),
            "/tmp/request".to_string(),
        );
        assert_eq!(
            consume_runner_selection(&mut env),
            Some("/tmp/request".to_string())
        );
        assert!(!env.contains_key(SUBPROCESS_RUNNER_ENV));
    }
}
