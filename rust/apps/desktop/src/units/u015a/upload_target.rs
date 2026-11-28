//! Rust port of the self-contained logic in `apps/desktop/scripts/upload-target.ts`:
//! argument validation, credential-launcher environment selection, and failure reporting.
//! Network upload, COS transport, EdgeOne purge, and release tagging integrate through
//! hooks owned by other migration units.

use std::collections::BTreeMap;

use super::types::desktop_target_platform;

pub const SUPPORTED_TARGETS: [&str; 3] = ["mac-arm64", "mac-x64", "win-x64"];

/// Invalid command arguments or release configuration, reported before network writes.
#[derive(Debug)]
pub struct DesktopUploadUsageError(pub String);

impl std::fmt::Display for DesktopUploadUsageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for DesktopUploadUsageError {}

pub fn target_name(value: &str) -> Result<String, DesktopUploadUsageError> {
    if !SUPPORTED_TARGETS.contains(&value) {
        return Err(DesktopUploadUsageError(format!(
            "desktop upload: unsupported target {}; expected {}",
            serde_json::to_string(value).unwrap_or_default(),
            SUPPORTED_TARGETS.join(", ")
        )));
    }
    Ok(value.to_string())
}

/// Deployment destination facts resolved from file-owned release settings, supplied by the
/// u015-external auto-update environment resolver.
pub struct UploadDestination {
    pub environment: String,
    pub bucket: String,
    pub secret_id_env_name: String,
    pub secret_key_env_name: String,
}

/// Use the credential launcher's selected deployment only when it matches the packaged
/// release destination. Returns release settings with only the selected credential pair
/// replaced.
pub fn resolve_credential_upload_environment(
    file_environment: &BTreeMap<String, String>,
    injected_environment: &BTreeMap<String, String>,
    selected: &str,
    bucket: &str,
    destination: &UploadDestination,
) -> Result<BTreeMap<String, String>, DesktopUploadUsageError> {
    if destination.environment != selected || destination.bucket != bucket {
        return Err(DesktopUploadUsageError(
            "desktop upload: credential launcher deployment or bucket differs from the packaged release destination"
                .to_string(),
        ));
    }
    let credential_bucket_name = format!(
        "{}_COS_BUCKET",
        if selected == "test" {
            "DOWNLOAD_TEST"
        } else {
            "DOWNLOAD_PROD"
        }
    );
    if injected_environment
        .get("DSH_DESKTOP_AUTO_UPDATE_ENV")
        .map(String::as_str)
        != Some(selected)
        || injected_environment
            .get(&credential_bucket_name)
            .map(String::as_str)
            != Some(bucket)
    {
        return Err(DesktopUploadUsageError(
            "desktop upload: credential launcher environment differs from its explicit arguments"
                .to_string(),
        ));
    }
    let mut out = file_environment.clone();
    for name in [
        &destination.secret_id_env_name,
        &destination.secret_key_env_name,
    ] {
        let value = injected_environment
            .get(name)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                DesktopUploadUsageError(format!("desktop upload: {name} is required"))
            })?;
        out.insert(name.clone(), value.clone());
    }
    Ok(out)
}

/// Parsed and validated upload command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadCommand {
    pub target: String,
    pub latest: bool,
    pub purge_only: bool,
    pub credential_launcher: bool,
    pub environment: Option<String>,
    pub bucket: Option<String>,
}

/// Parse arguments with the oracle's validation order and messages.
pub fn parse_upload_command(args: &[String]) -> Result<UploadCommand, DesktopUploadUsageError> {
    let mut positionals = Vec::new();
    let mut latest = false;
    let mut purge_only = false;
    let mut credential_launcher = false;
    let mut environment: Option<String> = None;
    let mut bucket: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--latest" => latest = true,
            "--purge-only" => purge_only = true,
            "--credential-launcher" => credential_launcher = true,
            "--environment" => {
                index += 1;
                environment = args.get(index).cloned();
                if environment.is_none() {
                    return Err(DesktopUploadUsageError(
                        "desktop upload: invalid arguments".to_string(),
                    ));
                }
            }
            "--bucket" => {
                index += 1;
                bucket = args.get(index).cloned();
                if bucket.is_none() {
                    return Err(DesktopUploadUsageError(
                        "desktop upload: invalid arguments".to_string(),
                    ));
                }
            }
            other if other.starts_with("--environment=") => {
                environment = Some(other["--environment=".len()..].to_string());
            }
            other if other.starts_with("--bucket=") => {
                bucket = Some(other["--bucket=".len()..].to_string());
            }
            other if other.starts_with('-') => {
                return Err(DesktopUploadUsageError(
                    "desktop upload: invalid arguments".to_string(),
                ));
            }
            positional => positionals.push(positional.to_string()),
        }
        index += 1;
    }
    if positionals.len() != 1 {
        return Err(DesktopUploadUsageError(
            "desktop upload: expected exactly one target".to_string(),
        ));
    }
    let target = target_name(&positionals[0])?;
    if purge_only && !latest {
        return Err(DesktopUploadUsageError(
            "desktop upload: --purge-only requires --latest".to_string(),
        ));
    }
    if credential_launcher {
        if environment.is_none() || bucket.is_none() {
            return Err(DesktopUploadUsageError(
                "desktop upload: credential launcher requires an explicit environment and bucket"
                    .to_string(),
            ));
        }
    } else if environment.is_some() || bucket.is_some() {
        return Err(DesktopUploadUsageError(
            "desktop upload: credential launcher requires an explicit environment and bucket"
                .to_string(),
        ));
    }
    if let Some(selected) = &environment {
        if selected != "test" && selected != "production" {
            return Err(DesktopUploadUsageError(
                "desktop upload: credential launcher environment must be test or production"
                    .to_string(),
            ));
        }
    }
    Ok(UploadCommand {
        target,
        latest,
        purge_only,
        credential_launcher,
        environment,
        bucket,
    })
}

/// Usage text emitted for invalid arguments, byte-identical to the oracle.
pub fn upload_usage_message(detail: Option<&str>) -> String {
    let inner = detail.unwrap_or("invalid arguments");
    format!(
        "desktop upload/purge: {inner}. Usage: upload-target.ts <target> [--latest [--purge-only]]; targets: mac-arm64, mac-x64, win-x64."
    )
}

/// Generic network failure text; no SDK details cross this boundary.
pub const UPLOAD_FAILURE_MESSAGE: &str = "desktop upload: failed; inspect the printed record directory if allocated. No automatic retry; reconcile remote state before another upload.";

/// Confirm the upload target's platform selection through the shared target mapping.
pub fn upload_target_platform(
    target: &str,
) -> Result<(&'static str, &'static str), DesktopUploadUsageError> {
    let name = target_name(target)?;
    let platform =
        desktop_target_platform(&name).map_err(|error| DesktopUploadUsageError(error))?;
    Ok((platform.platform, platform.arch))
}

use dsh_prelude::serde_json;

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn parse_rejects_missing_target() {
        assert!(parse_upload_command(&args(&[])).is_err());
        assert!(parse_upload_command(&args(&["win-x64", "extra"])).is_err());
    }

    #[test]
    fn parse_validates_purge_and_credential_rules() {
        assert!(parse_upload_command(&args(&["win-x64", "--purge-only"])).is_err());
        let ok = parse_upload_command(&args(&["win-x64", "--latest", "--purge-only"])).unwrap();
        assert!(ok.purge_only);
        assert!(parse_upload_command(&args(&["win-x64", "--environment", "test"])).is_err());
        assert!(
            parse_upload_command(&args(&[
                "win-x64",
                "--credential-launcher",
                "--environment",
                "beta",
                "--bucket",
                "b"
            ]))
            .is_err()
        );
        let launcher = parse_upload_command(&args(&[
            "win-x64",
            "--credential-launcher",
            "--environment",
            "test",
            "--bucket",
            "b",
        ]))
        .unwrap();
        assert!(launcher.credential_launcher);
    }

    #[test]
    fn credential_environment_replaces_only_credential_pair() {
        let file = BTreeMap::from([("KEEP".to_string(), "1".to_string())]);
        let injected = BTreeMap::from([
            (
                "DSH_DESKTOP_AUTO_UPDATE_ENV".to_string(),
                "test".to_string(),
            ),
            ("DOWNLOAD_TEST_COS_BUCKET".to_string(), "bucket".to_string()),
            ("ID".to_string(), "secret-id".to_string()),
            ("KEY".to_string(), "secret-key".to_string()),
        ]);
        let destination = UploadDestination {
            environment: "test".to_string(),
            bucket: "bucket".to_string(),
            secret_id_env_name: "ID".to_string(),
            secret_key_env_name: "KEY".to_string(),
        };
        let merged =
            resolve_credential_upload_environment(&file, &injected, "test", "bucket", &destination)
                .unwrap();
        assert_eq!(merged.get("ID").unwrap(), "secret-id");
        assert_eq!(merged.get("KEY").unwrap(), "secret-key");
        assert_eq!(merged.get("KEEP").unwrap(), "1");
        assert!(!merged.contains_key("DSH_DESKTOP_AUTO_UPDATE_ENV"));

        let wrong = resolve_credential_upload_environment(
            &file,
            &injected,
            "production",
            "bucket",
            &destination,
        );
        assert!(wrong.is_err());
    }
}
