//! Restricted-token process spawning seam.
//!
//! The native Windows implementation lives behind this trait so the sandbox
//! state machine is portable and testable. Method names and handle ownership
//! mirror the oracle's `spawnSandboxed`, `spawnSandboxedInherited`,
//! `drainPipe`, and `waitForProcessExit` operations.

use super::super::u108a::NativePtr;
use super::super::u108b::AclResult;

/// Command inputs shared by both restricted-process launch shapes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestrictedSpawnOptions {
    pub command: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub control_file_descriptor: Option<u8>,
}

/// Restricted-token child with piped stdio resources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpawnedNative {
    pub pid: u32,
    /// Process handle closed by `wait_for_exit`.
    pub process: NativePtr,
    /// Stdout pipe read end closed by `drain_pipe`.
    pub stdout_read: NativePtr,
    /// Stderr pipe read end closed by `drain_pipe`.
    pub stderr_read: NativePtr,
}

/// Restricted-token child assigned to a kill-on-close Job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpawnedInherited {
    pub pid: u32,
    /// Process handle closed by `wait_for_exit`.
    pub process: NativePtr,
    /// Job handle closed after the child settles.
    pub job: NativePtr,
}

/// Native process operations required by the ACL sandbox.
///
/// Cross-lane note: `dsh-win32-process` owns the general Windows process
/// owner in TypeScript. Its Rust migration currently exposes only a narrower
/// launcher, so this trait is the documented local facade for the exact
/// restricted-token operations the ACL backend consumes.
pub trait RestrictedProcessSpawner {
    fn spawn_sandboxed(
        &self,
        token: NativePtr,
        options: &RestrictedSpawnOptions,
    ) -> AclResult<SpawnedNative>;

    fn spawn_sandboxed_inherited(
        &self,
        token: NativePtr,
        options: &RestrictedSpawnOptions,
    ) -> AclResult<SpawnedInherited>;

    /// Read one pipe to EOF and always close its read handle.
    fn drain_pipe(&self, handle: NativePtr) -> AclResult<Vec<u8>>;

    /// Wait for the direct child and always close its process handle.
    fn wait_for_exit(&self, process: NativePtr) -> AclResult<u32>;
}

/// Quote one argument exactly per CommandLineToArgvW parsing.
pub fn quote_arg(argument: &str) -> String {
    if argument.is_empty() {
        return "\"\"".to_owned();
    }
    if !argument.chars().any(|ch| ch.is_whitespace() || ch == '"') {
        return argument.to_owned();
    }
    let mut quoted = String::from("\"");
    let mut index = 0;
    let chars: Vec<char> = argument.chars().collect();
    while index < chars.len() {
        let mut backslashes = 0;
        while index < chars.len() && chars[index] == '\\' {
            backslashes += 1;
            index += 1;
        }
        if index == chars.len() {
            quoted.push_str(&"\\".repeat(backslashes * 2));
        } else if chars[index] == '"' {
            quoted.push_str(&"\\".repeat(backslashes * 2 + 1));
            quoted.push('"');
        } else {
            quoted.push_str(&"\\".repeat(backslashes));
            quoted.push(chars[index]);
        }
        index += 1;
    }
    quoted.push('"');
    quoted
}

/// Build the mutable command line accepted by CreateProcessAsUserW.
pub fn build_command_line(program: &str, args: &[String]) -> String {
    std::iter::once(quote_arg(program))
        .chain(args.iter().map(|arg| quote_arg(arg)))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_uses_windows_argv_quoting() {
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg("plain\\"), "plain\\");
        assert_eq!(quote_arg("space and café"), "\"space and café\"");
        assert_eq!(quote_arg("a\\\"b"), "\"a\\\\\\\"b\"");
        assert_eq!(quote_arg("space \\"), "\"space \\\\\"");
        assert_eq!(
            build_command_line("C:\\Program Files\\app.exe", &[String::new(), "x".into()]),
            "\"C:\\Program Files\\app.exe\" \"\" x"
        );
    }
}
