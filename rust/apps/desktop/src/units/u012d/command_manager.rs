//! Command-management worker request/response logic.

use std::path::{Path, PathBuf};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Operations accepted by the private worker.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum CommandManagementOperation {
    Inspect,
    Install,
    Remove,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandManagementRequest {
    pub operation: CommandManagementOperation,
    /// Present for install/remove, after the exact 64-lowercase-hex confirmation rule.
    pub fingerprint: Option<String>,
}

#[derive(Debug)]
pub enum CommandManagementValidationError {
    InvalidOperation,
    MissingConfirmation,
}

impl std::fmt::Display for CommandManagementValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidOperation => "Invalid command-management operation.",
            Self::MissingConfirmation => "Missing command confirmation.",
        })
    }
}
impl std::error::Error for CommandManagementValidationError {}

impl CommandManagementValidationError {
    pub const fn code(&self) -> &'static str {
        "EINVAL"
    }
}

/// Parse the worker argv tail without trusting operation count or casing.
pub fn parse_command_management_args(
    args: &[String],
) -> Result<CommandManagementRequest, CommandManagementValidationError> {
    let operation = match args.first().map(String::as_str) {
        Some("inspect") => CommandManagementOperation::Inspect,
        Some("install") => CommandManagementOperation::Install,
        Some("remove") => CommandManagementOperation::Remove,
        _ => return Err(CommandManagementValidationError::InvalidOperation),
    };
    let expected = args.get(1).cloned().unwrap_or_default();
    if operation != CommandManagementOperation::Inspect
        && !(expected.len() == 64
            && expected
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()))
    {
        return Err(CommandManagementValidationError::MissingConfirmation);
    }
    Ok(CommandManagementRequest {
        operation,
        fingerprint: (operation != CommandManagementOperation::Inspect).then_some(expected),
    })
}

/// Fixed macOS mutation targets resolved before elevation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacOSCommandTargets {
    pub destination: PathBuf,
    pub launcher: PathBuf,
    pub link_helper: PathBuf,
}

pub fn macos_command_targets(resources: &Path) -> MacOSCommandTargets {
    MacOSCommandTargets {
        destination: PathBuf::from("/usr/local/bin/dsh"),
        launcher: resources.join("runtime/cli/bin/dsh"),
        link_helper: resources.join("runtime/cli/link-entry"),
    }
}

/// PowerShell executable and arguments used on Windows. Input is passed over stdin
/// as the exact JSON object shape used by the oracle.
pub fn windows_command_invocation(
    system_root: &str,
    resources: &Path,
) -> (PathBuf, Vec<String>, Value) {
    (
        Path::new(system_root).join("System32/WindowsPowerShell/v1.0/powershell.exe"),
        vec![
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-ExecutionPolicy".into(),
            "Bypass".into(),
            "-File".into(),
            resources
                .join("runtime/cli/command-path.ps1")
                .to_string_lossy()
                .into_owned(),
        ],
        dsh_prelude::serde_json::json!({
            "directory": resources.join("runtime/cli/bin"),
        }),
    )
}

/// Credential-free worker failure response written even when elevation strips stderr.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct CommandManagementFailure {
    pub ok: bool,
    pub code: String,
    pub message: String,
}

pub fn command_management_failure(code: &str, message: &str) -> String {
    format!(
        "{}\n",
        dsh_prelude::serde_json::to_string(&CommandManagementFailure {
            ok: false,
            code: code.to_string(),
            message: message.to_string(),
        })
        .unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argument_validation_exact() {
        assert!(parse_command_management_args(&["inspect".into()]).is_ok());
        assert!(matches!(
            parse_command_management_args(&["install".into()]),
            Err(CommandManagementValidationError::MissingConfirmation)
        ));
        assert!(parse_command_management_args(&["install".into(), "a".repeat(64)]).is_ok());
        assert!(parse_command_management_args(&["install".into(), "A".repeat(64)]).is_err());
    }
}
