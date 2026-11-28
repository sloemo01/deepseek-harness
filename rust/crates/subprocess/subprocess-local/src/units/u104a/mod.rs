use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

pub use crate::LocalExecutionProvider;

/// Resolve a host executable against a caller-supplied PATH and host directory.
pub fn resolve_executable(
    program: &OsStr,
    path: Option<&OsStr>,
    host_cwd: &Path,
) -> io::Result<PathBuf> {
    let name = Path::new(program);
    if program.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "subprocess-local: executable must be non-empty",
        ));
    }
    if name.is_absolute() {
        return resolve_candidate(name).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "subprocess-local: command {:?} is not an executable file",
                    program
                ),
            )
        });
    }
    if program.to_string_lossy().contains('/')
        || (cfg!(windows) && program.to_string_lossy().contains('\\'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "subprocess-local: command {:?} is a relative path; use an absolute path or a bare PATH name",
                program,
            ),
        ));
    }
    for directory in std::env::split_paths(path.unwrap_or(OsStr::new(""))) {
        let candidate = host_cwd.join(directory).join(name);
        #[cfg(windows)]
        if candidate.extension().is_none() {
            if let Some(path) = ["COM", "EXE", "BAT", "CMD"]
                .iter()
                .map(|suffix| candidate.with_extension(suffix))
                .find(|file| file.is_file())
            {
                return Ok(path);
            }
            continue;
        }
        if let Some(candidate) = resolve_candidate(&candidate) {
            return Ok(candidate);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!(
            "subprocess-local: command {:?} was not found on PATH",
            program
        ),
    ))
}

#[cfg(unix)]
fn resolve_candidate(path: &Path) -> Option<PathBuf> {
    rustix::fs::access(path, rustix::fs::Access::EXEC_OK).ok()?;
    path.is_file().then(|| path.to_path_buf())
}

#[cfg(not(unix))]
fn resolve_candidate(path: &Path) -> Option<PathBuf> {
    path.is_file().then(|| path.to_path_buf())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn executable_lookup_verifies_absolute_paths_and_never_uses_relative_program_paths() {
        let cwd = Path::new("/");
        assert_eq!(
            resolve_executable(OsStr::new("sh"), Some(OsStr::new("bin")), cwd).unwrap(),
            Path::new("/bin/sh")
        );
        assert_eq!(
            resolve_executable(OsStr::new("/bin/sh"), None, cwd).unwrap(),
            Path::new("/bin/sh")
        );
        for program in ["", "./sh", "bin/sh"] {
            let error = resolve_executable(OsStr::new(program), None, cwd).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
        for program in ["/bin", "sh"] {
            let error = resolve_executable(OsStr::new(program), None, cwd).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
        }
    }
}

pub mod environment;
pub mod output;
pub mod process_inspector;
pub mod runner_protocol;
pub mod shell_activity;

pub use environment::{
    DSH_ENV_PREFIX, child_env, scrub_env, scrubbed_parent_env, sensitive_env_name,
};
pub use output::{CollectedOutput, CollectorRead, OutputCollector, SpillOptions};
pub use process_inspector::{
    GroupLiveMember, ProcStat, ProcessIdentity, ProcessRow, ProcessSnapshot,
    linux_process_group_live_member, parse_proc_stat, parse_syscall, process_tree, quiescent,
};
pub use runner_protocol::{
    LinuxLaunchFiles, LinuxLaunchRequest, LinuxStartupError, SerializedRunnerError,
    WindowsRunnerResult, WindowsStartRequest, cleanup_linux_launch_files,
    consume_linux_launch_request, create_linux_launch_files, is_windows_terminate_request,
    linux_launch_files_from_locator, parse_windows_runner_result, parse_windows_start_request,
    read_linux_startup_error, serialize_runner_error, write_linux_startup_error,
};
pub use shell_activity::{
    ShellActivity, ShellLaunchSpec, TerminalActivity, TerminalActivityState,
    bash_integration_script, parse_activity_record, prepare_shell_activity, zsh_integration_script,
};
