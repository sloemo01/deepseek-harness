pub use crate::{
    ExpiryPolicy, SandboxProvider, ShellConfig, ShellExecutor, ShellRequest, ShellSpec,
};
use dsh_subprocess_subprocess::RunningProcess;
pub use dsh_subprocess_subprocess::units::u111c::DSH_ENV_PREFIX;
use std::{collections::BTreeMap, ffi::OsString, io};

pub type ManagedEnvironment = BTreeMap<OsString, OsString>;

pub trait ShellService: Send + Sync {
    fn resolve(&self, request: ShellRequest) -> io::Result<ShellSpec>;
    fn execute(&self, spec: ShellSpec) -> io::Result<Box<dyn RunningProcess>>;
}

impl ShellService for ShellExecutor {
    fn resolve(&self, request: ShellRequest) -> io::Result<ShellSpec> {
        self.resolve(request)
    }

    fn execute(&self, spec: ShellSpec) -> io::Result<Box<dyn RunningProcess>> {
        self.execute(spec)
    }
}

pub fn apply_managed_environment(request: &mut ShellRequest, managed: ManagedEnvironment) {
    for (key, value) in managed {
        #[cfg(windows)]
        request.env.retain(|candidate, _| {
            !candidate
                .to_string_lossy()
                .eq_ignore_ascii_case(&key.to_string_lossy())
        });
        request.env.insert(key, Some(value));
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ExitStatus<'a> {
    Code(u32),
    Signal(&'a str),
}

pub fn parse_exit_status(text: &str) -> (&str, ExitStatus<'_>) {
    if let Some((body, line)) = text.rsplit_once('\n') {
        if let Some(signal) = line
            .strip_prefix("[killed by signal: ")
            .and_then(|line| line.strip_suffix(']'))
            && !signal.is_empty()
            && !signal.contains(']')
        {
            return (body, ExitStatus::Signal(signal));
        }
        if let Some(digits) = line
            .strip_prefix("[exit code: ")
            .and_then(|line| line.strip_suffix(']'))
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && let Ok(code) = digits.parse()
        {
            return (body, ExitStatus::Code(code));
        }
    }
    (text, ExitStatus::Code(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_status_is_only_taken_from_a_final_marker_line() {
        assert_eq!(
            parse_exit_status("out\n[exit code: 4]"),
            ("out", ExitStatus::Code(4))
        );
        assert_eq!(
            parse_exit_status("\n[killed by signal: SIGINT]"),
            ("", ExitStatus::Signal("SIGINT"))
        );
        assert_eq!(parse_exit_status(""), ("", ExitStatus::Code(0)));
        for output in [
            "[exit code: 4]",
            "out\n[exit code: -4]",
            "out\n[exit code: 4]\nmore",
        ] {
            assert_eq!(parse_exit_status(output), (output, ExitStatus::Code(0)));
        }
    }

    #[test]
    fn managed_overlay_wins_over_ordinary_request_environment() {
        let mut request = ShellRequest::default();
        request.env.insert("DSH_SHELL".into(), Some("0".into()));
        request.env.insert("WORK".into(), Some("value".into()));
        apply_managed_environment(
            &mut request,
            ManagedEnvironment::from([("DSH_SHELL".into(), "1".into())]),
        );
        assert_eq!(request.env[&OsString::from("DSH_SHELL")], Some("1".into()));
        assert_eq!(request.env[&OsString::from("WORK")], Some("value".into()));
    }
}
