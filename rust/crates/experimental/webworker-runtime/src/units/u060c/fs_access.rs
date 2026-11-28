//! Path resolution and diagnostics shared by every program, ported from
//! `packages/experimental/webworker-runtime/src/shell/fs-access.ts`.

use super::posix::resolve2;
use super::shell_types::ShellFsError;

/// Resolve one shell word into an absolute VFS path.
pub fn resolve_in(cwd: &str, path: &str) -> String {
    resolve2(cwd, path)
}

/// Restate a filesystem failure the way a shell utility reports it, so the
/// model reads `cat: /dsh/none: No such file or directory` instead of a Node
/// error string. Returns the single-line diagnostic, without a trailing newline.
pub fn describe_failure(program: &str, path: &str, error: &ShellFsError) -> String {
    let reason = match error.code.as_str() {
        "ENOENT" => "No such file or directory".to_string(),
        "ENOTDIR" => "Not a directory".to_string(),
        "EISDIR" => "Is a directory".to_string(),
        "ENOTEMPTY" => "Directory not empty".to_string(),
        "EEXIST" => "File exists".to_string(),
        _ => error.message.clone(),
    };
    format!("{program}: {path}: {reason}")
}

/// Build a Node-shaped filesystem error, for the conditions this layer detects
/// itself and for transports that can carry a code but not a class.
pub fn filesystem_error(code: &str, syscall: &str, path: &str) -> ShellFsError {
    let reason = if code == "EACCES" {
        "permission denied".to_string()
    } else {
        format!("{syscall} failed")
    };
    let message = format!("{code}: {reason}, {syscall} '{path}'");
    ShellFsError {
        code: code.to_string(),
        syscall: syscall.to_string(),
        path: path.to_string(),
        message,
    }
}
