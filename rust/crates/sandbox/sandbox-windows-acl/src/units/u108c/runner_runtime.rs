//! Executable runner orchestration behind the stable argv contract.
//!
//! The portable capture form returns the exact stderr lines instead of writing
//! them directly, so tests and embedders can assert the runner-failure dialect;
//! `run_runner` is the process-facing adapter that prints those lines.

use super::super::u108a::assert_temp_root_outside_workspace;
use super::super::u108a::runner::{AclMode, RUNNER_FAILURE_EXIT, RUNNER_SIGNATURE};
use super::super::u108a::{temp_write_sid, workspace_write_sid};
use super::super::u108b::{AclError, AclResult, Win32Bindings};
use super::sandbox::{
    AclSandbox, AclSandboxOptions, AclSandboxSpawnOptions, AclStdio, TempDirOption,
};
use super::spawn::RestrictedProcessSpawner;
use dsh_prelude::uuid::Uuid;
use std::path::Path;

pub const SUBPROCESS_CONTROL_ENV: &str = "DSH_SUBPROCESS_CONTROL";
pub const SUBPROCESS_CONTROL_FD: u8 = 7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerArgs {
    pub workspace: String,
    pub temp: String,
    pub mode: AclMode,
    pub write_sid: Option<String>,
    pub temp_write_sid: Option<String>,
    pub command: String,
    pub args: Vec<String>,
}

fn detail_error(detail: impl Into<String>) -> AclError {
    AclError::message(detail.into())
}

/// Parse the runner argv contract with the oracle's exact validation text.
pub fn parse_runner_args(raw: &[String]) -> AclResult<RunnerArgs> {
    let mut workspace = None;
    let mut temp = None;
    let mut mode = None;
    let mut write_sid = None;
    let mut parsed_temp_write_sid = None;
    let mut index = 0usize;
    while index < raw.len() {
        let token = &raw[index];
        if token == "--" {
            index += 1;
            break;
        }
        index += 1;
        let Some(value) = raw.get(index) else {
            return Err(detail_error(format!("missing value after {token}")));
        };
        match token.as_str() {
            "--workspace" => workspace = Some(value.clone()),
            "--temp" => temp = Some(value.clone()),
            "--mode" => mode = Some(value.clone()),
            "--write-sid" => write_sid = Some(value.clone()),
            "--temp-write-sid" => parsed_temp_write_sid = Some(value.clone()),
            _ => return Err(detail_error(format!("unknown argument: {token}"))),
        }
        index += 1;
    }
    let workspace = workspace.ok_or_else(|| detail_error("missing --workspace"))?;
    let temp = temp.ok_or_else(|| detail_error("missing --temp"))?;
    let mode = match mode.as_deref() {
        Some("read-only") => AclMode::ReadOnly,
        Some("workspace-write") => AclMode::WorkspaceWrite,
        other => {
            return Err(detail_error(format!(
                "unknown mode: {}",
                other.unwrap_or("undefined")
            )));
        }
    };
    let argv = raw.get(index..).unwrap_or(&[]);
    let Some(command) = argv.first() else {
        return Err(detail_error("missing command after --"));
    };
    Ok(RunnerArgs {
        workspace,
        temp,
        mode,
        write_sid,
        temp_write_sid: parsed_temp_write_sid,
        command: command.clone(),
        args: argv[1..].to_vec(),
    })
}

fn require_directory(label: &str, path: &str) -> AclResult<()> {
    if Path::new(path).is_dir() {
        Ok(())
    } else {
        Err(detail_error(format!(
            "{label} is not an existing directory: {path}"
        )))
    }
}

fn make_private_temp(parent: &str) -> AclResult<String> {
    // Node's mkdtemp uses six random base64-ish characters after the prefix.
    // Hex keeps the same collision resistance and filesystem-safe shape.
    for _ in 0..32_767 {
        // libuv fills the six mkdtemp positions by repeated division of one
        // random u64 through base 62 over this exact alphabet.
        const ALPHABET: &[u8; 62] =
            b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let uuid_bytes = *Uuid::new_v4().as_bytes();
        let mut value = u64::from_le_bytes(uuid_bytes[..8].try_into().expect("slice length"));
        let suffix = (0..6)
            .map(|_| {
                let ch = ALPHABET[(value % 62) as usize] as char;
                value /= 62;
                ch
            })
            .collect::<String>();
        let path = Path::new(parent).join(format!("dsh-{suffix}"));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path.to_string_lossy().into_owned()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(AclError::message(
        "unable to allocate a private temp directory",
    ))
}

/// Captured runner outcome. `stderr_lines` excludes the trailing newline that
/// the process adapter prints for each line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerOutput {
    pub exit_code: u32,
    pub stderr_lines: Vec<String>,
}

fn failure(detail: impl std::fmt::Display) -> RunnerOutput {
    RunnerOutput {
        exit_code: RUNNER_FAILURE_EXIT as u32,
        stderr_lines: vec![format!("{RUNNER_SIGNATURE}: {detail}")],
    }
}

#[cfg(windows)]
fn close_control_fd_best_effort() {
    #[link(name = "ucrt")]
    unsafe extern "C" {
        fn _close(fd: i32) -> i32;
    }
    unsafe {
        let _ = _close(i32::from(SUBPROCESS_CONTROL_FD));
    }
}

#[cfg(not(windows))]
fn close_control_fd_best_effort() {}

/// Execute the runner with an injected backend and capture its stderr dialect.
pub fn execute_runner_captured<B>(raw_args: &[String], api: B) -> RunnerOutput
where
    B: Win32Bindings + RestrictedProcessSpawner + Send + Sync + 'static,
{
    match execute_runner_inner(raw_args, api) {
        Ok(output) => output,
        Err(error) => failure(error),
    }
}

fn execute_runner_inner<B>(raw_args: &[String], api: B) -> Result<RunnerOutput, String>
where
    B: Win32Bindings + RestrictedProcessSpawner + Send + Sync + 'static,
{
    let parsed = parse_runner_args(raw_args).map_err(|error| error.to_string())?;
    require_directory("--workspace", &parsed.workspace).map_err(|error| error.to_string())?;
    require_directory("--temp", &parsed.temp).map_err(|error| error.to_string())?;

    let seam_managed = parsed.write_sid.is_some() || parsed.temp_write_sid.is_some();
    if parsed.mode == AclMode::ReadOnly && seam_managed {
        return Err("read-only does not accept --write-sid or --temp-write-sid".into());
    }
    if parsed.mode == AclMode::WorkspaceWrite
        && parsed.write_sid.is_some() != parsed.temp_write_sid.is_some()
    {
        return Err("workspace-write requires --write-sid and --temp-write-sid together".into());
    }
    if parsed.mode == AclMode::WorkspaceWrite {
        assert_temp_root_outside_workspace(Path::new(&parsed.workspace), Path::new(&parsed.temp))
            .map_err(|error| error.to_string())?;
    }

    if api.set_console_ctrl_handler_null(1) == 0 {
        return Err(format!(
            "SetConsoleCtrlHandler failed (Win32 {})",
            api.get_last_error()
        ));
    }

    let mut stderr_lines = Vec::new();
    let mut owned_temp_dir: Option<String> = None;
    let mut sandbox: Option<AclSandbox<B>> = None;
    let result = (|| -> Result<u32, String> {
        let mut private_temp_dir: Option<String> = None;
        let mut write_sid = None;
        let mut private_temp_sid = None;
        if parsed.mode == AclMode::WorkspaceWrite {
            let workspace_sid = workspace_write_sid(&parsed.workspace);
            if seam_managed {
                if parsed.write_sid.as_deref() != Some(workspace_sid.as_str()) {
                    return Err("--write-sid does not match --workspace".into());
                }
                private_temp_dir = Some(parsed.temp.clone());
                let temp_sid = temp_write_sid(&parsed.temp);
                if parsed.temp_write_sid.as_deref() != Some(temp_sid.as_str()) {
                    return Err("--temp-write-sid does not match --temp".into());
                }
                private_temp_sid = Some(temp_sid);
            } else {
                let owned = make_private_temp(&parsed.temp).map_err(|error| error.to_string())?;
                private_temp_sid = Some(temp_write_sid(&owned));
                private_temp_dir = Some(owned.clone());
                owned_temp_dir = Some(owned);
            }
            write_sid = Some(workspace_sid);
        }

        let temp_option = match &private_temp_dir {
            Some(path) => TempDirOption::Directory(path.clone()),
            None => TempDirOption::Disabled,
        };
        sandbox = Some(
            AclSandbox::new(
                AclSandboxOptions {
                    writable_dirs: if parsed.mode == AclMode::WorkspaceWrite {
                        vec![parsed.workspace.clone()]
                    } else {
                        Vec::new()
                    },
                    temp_dir: temp_option,
                    write_sid,
                    temp_write_sid: private_temp_sid,
                    mode: parsed.mode,
                    manage_dacls: Some(!seam_managed),
                },
                api,
            )
            .map_err(|error| error.to_string())?,
        );
        let instance = sandbox
            .as_mut()
            .expect("sandbox assigned immediately above");
        instance.init().map_err(|error| error.to_string())?;

        if let Some(private) = &private_temp_dir {
            if instance_backend(&instance).set_environment_variable_w("TMP", private) == 0 {
                return Err(format!(
                    "SetEnvironmentVariableW TMP failed (Win32 {})",
                    instance_backend(&instance).get_last_error()
                ));
            }
            if instance_backend(&instance).set_environment_variable_w("TEMP", private) == 0 {
                return Err(format!(
                    "SetEnvironmentVariableW TEMP failed (Win32 {})",
                    instance_backend(&instance).get_last_error()
                ));
            }
        }

        let control_requested =
            std::env::var(SUBPROCESS_CONTROL_ENV).ok().as_deref() == Some("pipe");
        let mut spawn = AclSandboxSpawnOptions::new(parsed.command.clone());
        spawn.args = parsed.args.clone();
        spawn.stdio = AclStdio::Inherit;
        if control_requested {
            spawn.control_file_descriptor = Some(SUBPROCESS_CONTROL_FD);
        }
        let mut child = instance.spawn(spawn).map_err(|error| error.to_string())?;
        if control_requested {
            close_control_fd_best_effort();
        }
        let settled = child.wait().map_err(|error| error.to_string())?;
        Ok(settled.exit_code)
    })();

    // Cleanup failures must not mask the child's exit code: report and continue.
    if let Some(instance) = sandbox.as_mut() {
        if let Err(error) = instance.dispose() {
            stderr_lines.push(format!("{RUNNER_SIGNATURE}: cleanup: {error}"));
        }
    }
    if let Some(path) = owned_temp_dir {
        if let Err(error) = std::fs::remove_dir_all(&path) {
            stderr_lines.push(format!("{RUNNER_SIGNATURE}: cleanup: {error}"));
        }
    }
    match result {
        Ok(exit_code) => Ok(RunnerOutput {
            exit_code,
            stderr_lines,
        }),
        Err(error) => {
            stderr_lines.insert(0, format!("{RUNNER_SIGNATURE}: {error}"));
            Ok(RunnerOutput {
                exit_code: RUNNER_FAILURE_EXIT as u32,
                stderr_lines,
            })
        }
    }
}

fn instance_backend<B>(instance: &AclSandbox<B>) -> &B
where
    B: Win32Bindings + RestrictedProcessSpawner + Send + Sync + 'static,
{
    instance.backend()
}

/// Process-facing runner adapter: print the exact stderr lines and return the
/// exit code the caller must mirror as its process exit status.
pub fn run_runner<B>(raw_args: &[String], api: B) -> u32
where
    B: Win32Bindings + RestrictedProcessSpawner + Send + Sync + 'static,
{
    let output = execute_runner_captured(raw_args, api);
    for line in &output.stderr_lines {
        eprintln!("{line}");
    }
    output.exit_code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(rows: &[&str]) -> Vec<String> {
        rows.iter().map(|row| (*row).to_owned()).collect()
    }

    #[test]
    fn parses_stable_runner_contract() {
        let parsed = parse_runner_args(&strings(&[
            "--workspace",
            "w",
            "--temp",
            "t",
            "--mode",
            "workspace-write",
            "--write-sid",
            "S-1-4-1-2",
            "--temp-write-sid",
            "S-1-4-3-4-1",
            "--",
            "cmd",
            "/c",
            "echo",
        ]))
        .unwrap();
        assert_eq!(parsed.mode, AclMode::WorkspaceWrite);
        assert_eq!(parsed.command, "cmd");
        assert_eq!(parsed.args, vec!["/c", "echo"]);
    }

    #[test]
    fn malformed_contract_text_matches_oracle() {
        assert_eq!(
            parse_runner_args(&strings(&["--workspace"]))
                .unwrap_err()
                .to_string(),
            "missing value after --workspace"
        );
        assert_eq!(
            parse_runner_args(&strings(&[
                "--workspace",
                "w",
                "--temp",
                "t",
                "--mode",
                "x",
                "--",
                "cmd"
            ]))
            .unwrap_err()
            .to_string(),
            "unknown mode: x"
        );
    }
}
