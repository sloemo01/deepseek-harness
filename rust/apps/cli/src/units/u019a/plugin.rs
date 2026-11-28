//! Profile plugin-management command semantics.
//!
//! The package-manager subprocess belongs to the integration layer. This unit
//! owns exact DSH version-exemption argument parsing, warnings, output text,
//! Desktop reservation, and package-manager failure diagnostics.

use std::path::{Path, PathBuf};

/// Parsed DSH plugin-version exemption command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionCommand {
    ListExemptions,
    Allow {
        package_version: String,
        runtime_version: String,
        accept_risk: bool,
    },
    Revoke {
        package_version: String,
        runtime_version: String,
    },
}

/// Parse the version-command prefix, returning `None` when `args` are an
/// ordinary pnpm command to forward.
pub fn parse_version_command(args: &[String]) -> Result<Option<VersionCommand>, String> {
    let Some(command) = args.first().map(String::as_str) else {
        return Ok(None);
    };
    if !matches!(
        command,
        "allow-version" | "revoke-version" | "version-exemptions"
    ) {
        return Ok(None);
    }
    let rest = &args[1..];
    let mut package_version = None;
    let mut runtime_version = None;
    let mut accept_risk = false;
    let mut index = 0;
    while index < rest.len() {
        let argument = &rest[index];
        if argument == "--accept-risk" && command == "allow-version" && !accept_risk {
            accept_risk = true;
        } else if argument == "--dsh-version" && runtime_version.is_none() {
            index += 1;
            if index >= rest.len() {
                return Err(format!(
                    "usage: dsh plugin {command} <package@version> --dsh-version <exact>{}",
                    if command == "allow-version" {
                        " --accept-risk"
                    } else {
                        ""
                    }
                ));
            }
            runtime_version = Some(rest[index].clone());
        } else if let Some(value) = argument.strip_prefix("--dsh-version=") {
            if runtime_version.is_none() {
                runtime_version = Some(value.to_owned());
            } else {
                return Err(format!("unexpected argument {}", json(argument)));
            }
        } else if !argument.starts_with('-') && package_version.is_none() {
            package_version = Some(argument.clone());
        } else {
            return Err(format!("unexpected argument {}", json(argument)));
        }
        index += 1;
    }
    if command == "version-exemptions" {
        if !rest.is_empty() {
            return Err("usage: dsh plugin version-exemptions".to_owned());
        }
        return Ok(Some(VersionCommand::ListExemptions));
    }
    let (Some(package_version), Some(runtime_version)) = (package_version, runtime_version) else {
        return Err(format!(
            "usage: dsh plugin {command} <package@version> --dsh-version <exact>{}",
            if command == "allow-version" {
                " --accept-risk"
            } else {
                ""
            }
        ));
    };
    Ok(Some(match command {
        "allow-version" => VersionCommand::Allow {
            package_version,
            runtime_version,
            accept_risk,
        },
        _ => VersionCommand::Revoke {
            package_version,
            runtime_version,
        },
    }))
}

fn json(value: &str) -> String {
    dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| value.to_owned())
}

/// Warning printed before an allow operation mutates profile compatibility data.
pub fn allow_version_warning() -> &'static str {
    "dsh: warning: allowing incompatible plugin versions can break the application or corrupt data. Approval applies only to the exact package and DSH versions.\n"
}

/// Success line for allow/revoke.
pub fn version_command_success(command: &VersionCommand) -> Option<String> {
    match command {
        VersionCommand::ListExemptions => None,
        VersionCommand::Allow {
            package_version,
            runtime_version,
            ..
        } => Some(format!(
            "dsh: allowed {package_version} for DSH {runtime_version}\n"
        )),
        VersionCommand::Revoke {
            package_version,
            runtime_version,
        } => Some(format!(
            "dsh: revoked {package_version} for DSH {runtime_version}\n"
        )),
    }
}

/// Desktop's reserved profile must already be initialized by the application.
pub fn require_desktop_profile(dir: &Path) -> Result<(), String> {
    if dir.join("package.json").exists() {
        Ok(())
    } else {
        Err(format!(
            "profile \"desktop\" is managed exclusively by the Electron application; expected {}",
            dir.display()
        ))
    }
}

/// Whether an argument is a Git-hosted package specifier whose prepare script
/// needs an explicit pnpm build allowance.
pub fn is_git_hosted_plugin_spec(argument: &str) -> bool {
    argument.starts_with("git+")
        || argument.starts_with("github:")
        || argument.contains(".git#")
        || argument.ends_with(".git")
}

/// Final package-manager diagnostics in emission order.
pub fn package_result_diagnostics(
    profile: &str,
    exit_code: i32,
    log_path: Option<&Path>,
    incompatible: &[(String, String, String)],
    args: &[String],
) -> Vec<String> {
    let mut lines = Vec::new();
    if exit_code == 127 {
        lines.push(
            "dsh: pnpm was not found; install pnpm and make it available on PATH.\n".to_owned(),
        );
    }
    for (name, version, runtime_version) in incompatible {
        lines.push(format!(
            "dsh: to accept the risk, run: dsh plugin --profile {profile} allow-version {name}@{version} --dsh-version {runtime_version} --accept-risk\n"
        ));
    }
    if exit_code != 0 {
        if let Some(log_path) = log_path {
            lines.push(format!(
                "dsh: plugin command failed; diagnostics: {}\n",
                log_path.display()
            ));
        }
        if args
            .iter()
            .any(|argument| is_git_hosted_plugin_spec(argument))
        {
            lines.push(format!(
                "dsh: git-hosted plugins build on install via their prepare script, which pnpm blocks until allowed — add the exact key pnpm printed above under allowBuilds in {}, then re-run\n",
                PathBuf::from("profiles").join(profile).join("pnpm-workspace.yaml").display()
            ));
        }
    }
    lines
}

/// Operation limits pinned by the TypeScript launcher.
pub const PLUGIN_OUTPUT_BYTES: usize = 16_384;
pub const PLUGIN_LOCK_WAIT_MS: u64 = 120_000;
pub const PLUGIN_LOOKUP_TIMEOUT_MS: u64 = 120_000;

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn parses_allow_version() {
        let parsed = parse_version_command(&strings(&[
            "allow-version",
            "pkg@1",
            "--dsh-version",
            "2",
            "--accept-risk",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(
            parsed,
            VersionCommand::Allow {
                package_version: "pkg@1".into(),
                runtime_version: "2".into(),
                accept_risk: true,
            }
        );
    }

    #[test]
    fn ordinary_pnpm_is_forwarded() {
        assert_eq!(
            parse_version_command(&strings(&["add", "pkg"])).unwrap(),
            None
        );
    }

    #[test]
    fn git_spec_detection_matches_prefixes() {
        assert!(is_git_hosted_plugin_spec("git+https://x/repo.git"));
        assert!(is_git_hosted_plugin_spec("github:owner/repo"));
        assert!(is_git_hosted_plugin_spec("https://x/repo.git#v1"));
        assert!(!is_git_hosted_plugin_spec("lodash"));
    }
}
