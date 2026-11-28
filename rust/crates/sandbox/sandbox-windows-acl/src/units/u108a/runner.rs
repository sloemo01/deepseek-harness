//! Stable argv contract and mode decisions for the windows-acl runner.

use std::path::Path;

use super::workspace_sid::{temp_write_sid, workspace_write_sid};

pub const RUNNER_SIGNATURE: &str = "windows-acl-run";
pub const RUNNER_FAILURE_EXIT: i32 = 127;

/// Sandbox mode selecting the restricted token's write capability list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AclMode {
    ReadOnly,
    WorkspaceWrite,
}

impl AclMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
        }
    }
}

/// Parsed runner invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedArgs {
    pub workspace: String,
    pub temp: String,
    pub mode: AclMode,
    pub write_sid: Option<String>,
    pub temp_write_sid: Option<String>,
    pub command: String,
    pub args: Vec<String>,
}

fn fail(detail: impl Into<String>) -> String {
    format!("{}: {}", RUNNER_SIGNATURE, detail.into())
}

/// Parse the stable argv contract:
/// `--workspace <dir> --temp <dir> --mode <mode> [--write-sid S
/// --temp-write-sid S] -- <argv...>`.
pub fn parse_args(raw: &[String]) -> Result<ParsedArgs, String> {
    let mut workspace = None;
    let mut temp = None;
    let mut mode = None;
    let mut write_sid = None;
    let mut temp_write_sid = None;
    let mut index = 0usize;
    while index < raw.len() {
        let token = &raw[index];
        if token == "--" {
            index += 1;
            break;
        }
        index += 1;
        let Some(value) = raw.get(index) else {
            return Err(fail(format!("missing value after {token}")));
        };
        match token.as_str() {
            "--workspace" => workspace = Some(value.clone()),
            "--temp" => temp = Some(value.clone()),
            "--mode" => mode = Some(value.clone()),
            "--write-sid" => write_sid = Some(value.clone()),
            "--temp-write-sid" => temp_write_sid = Some(value.clone()),
            _ => return Err(fail(format!("unknown argument: {token}"))),
        }
        index += 1;
    }
    let workspace = workspace.ok_or_else(|| fail("missing --workspace"))?;
    let temp = temp.ok_or_else(|| fail("missing --temp"))?;
    let mode = match mode.as_deref() {
        Some("read-only") => AclMode::ReadOnly,
        Some("workspace-write") => AclMode::WorkspaceWrite,
        other => {
            return Err(fail(format!(
                "unknown mode: {}",
                other.unwrap_or("<missing>")
            )));
        }
    };
    let argv = raw.get(index..).unwrap_or(&[]);
    let Some(command) = argv.first() else {
        return Err(fail("missing command after --"));
    };
    Ok(ParsedArgs {
        workspace,
        temp,
        mode,
        write_sid,
        temp_write_sid,
        command: command.clone(),
        args: argv[1..].to_vec(),
    })
}

/// Validate both directories at the runner boundary in both modes; a provider
/// bug must fail loudly before any restricted token or child exists.
pub fn require_directory(label: &str, path: &Path) -> Result<(), String> {
    if path.is_dir() {
        Ok(())
    } else {
        Err(fail(format!(
            "{label} is not an existing directory: {}",
            path.display()
        )))
    }
}

/// Whether callers supplied the seam-managed grant pair. The pair is atomic:
/// one half without the other is malformed because ownership/revocation would
/// become ambiguous.
pub fn seam_managed_sids(parsed: &ParsedArgs) -> Result<Option<(&str, &str)>, String> {
    match (
        parsed.write_sid.as_deref(),
        parsed.temp_write_sid.as_deref(),
    ) {
        (Some(write), Some(temp)) => Ok(Some((write, temp))),
        (None, None) => Ok(None),
        _ => Err(fail(
            "--write-sid and --temp-write-sid must be supplied together",
        )),
    }
}

/// Derive the SID expected for the workspace path and verify a supplied SID
/// against it. This closes seam/provider mismatches before a child is spawned.
pub fn verify_workspace_sid(parsed: &ParsedArgs, canonical_workspace: &str) -> Result<(), String> {
    if let Some(supplied) = &parsed.write_sid
        && *supplied != workspace_write_sid(canonical_workspace)
    {
        return Err(fail("--write-sid does not match the canonical workspace"));
    }
    Ok(())
}

/// Derive the standalone temp SID for one private directory. Seam-managed
/// invocations use their supplied SID instead after path validation.
pub fn standalone_temp_sid(private_temp_dir: &str) -> String {
    temp_write_sid(private_temp_dir)
}

/// Select whether capability SIDs join the restricted token's restricting
/// list. Read-only deliberately carries no capability SID, making standing
/// workspace ACEs inert while preserving cheap re-upgrade.
pub fn restricting_list_includes_capabilities(mode: AclMode) -> bool {
    mode == AclMode::WorkspaceWrite
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vecstr(rows: &[&str]) -> Vec<String> {
        rows.iter().map(|row| row.to_string()).collect()
    }

    #[test]
    fn parses_stable_contract() {
        let parsed = parse_args(&vecstr(&[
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
    fn malformed_pairs_and_missing_commands_fail() {
        let missing = parse_args(&vecstr(&["--workspace", "w"]));
        assert!(missing.unwrap_err().starts_with(RUNNER_SIGNATURE));
        let pair = parse_args(&vecstr(&[
            "--workspace",
            "w",
            "--temp",
            "t",
            "--mode",
            "read-only",
            "--write-sid",
            "S",
            "--",
            "x",
        ]))
        .unwrap();
        assert!(seam_managed_sids(&pair).is_err());
    }

    #[test]
    fn read_only_excludes_capabilities() {
        assert!(!restricting_list_includes_capabilities(AclMode::ReadOnly));
        assert!(restricting_list_includes_capabilities(
            AclMode::WorkspaceWrite
        ));
    }
}
