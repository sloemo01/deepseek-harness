//! Rust port of `apps/desktop/scripts/verify-macos-signature.mjs`: sign runtime code and
//! verify that packaged macOS artifacts carry the company release identity.

use std::path::Path;

/// Public release identity expected in signature metadata.
#[derive(Clone, Debug)]
pub struct MacOSSigningIdentity {
    pub signing_identity: String,
    pub team_id: String,
}

/// Reject signature metadata that does not name the company release authority and team.
/// `details` is the output of `codesign --display --verbose=4`.
pub fn assert_macos_signature_details(
    details: &str,
    expected: &MacOSSigningIdentity,
) -> Result<(), String> {
    let fields: Vec<&str> = details.lines().map(str::trim).collect();
    let expected_authority = format!(
        "Authority=Developer ID Application: {}",
        expected.signing_identity
    );
    let expected_team = format!("TeamIdentifier={}", expected.team_id);
    let missing: Vec<String> = [expected_authority, expected_team]
        .iter()
        .filter(|field| !fields.iter().any(|line| line == field))
        .cloned()
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "desktop macOS signing: signature does not match the release identity; missing {}",
            missing.join(", ")
        ));
    }
    Ok(())
}

/// Require the signature properties Apple validates for executable runtime content.
pub fn assert_macos_runtime_signature_details(
    details: &str,
    expected: &MacOSSigningIdentity,
) -> Result<(), String> {
    assert_macos_signature_details(details, expected)?;
    let fields: Vec<&str> = details.lines().map(str::trim).collect();
    if !fields
        .iter()
        .any(|line| line.starts_with("Timestamp=") && line.len() > "Timestamp=".len())
    {
        return Err("desktop macOS signing: runtime signature has no secure timestamp".to_string());
    }
    let hardened = fields.iter().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.contains("flags=0x") && {
            // Match `flags=0x<hex>(runtime)` followed by whitespace or end of line.
            let Some(start) = lower.find("flags=0x") else {
                return false;
            };
            let rest = &lower[start + "flags=0x".len()..];
            let hex_len = rest.chars().take_while(|c| c.is_ascii_hexdigit()).count();
            if hex_len == 0 {
                return false;
            }
            let after = &rest[hex_len..];
            if !after.starts_with("(runtime)") {
                return false;
            }
            let tail = &after["(runtime)".len()..];
            tail.is_empty() || tail.starts_with(char::is_whitespace)
        }
    });
    if !hardened {
        return Err(
            "desktop macOS signing: runtime signature does not enable hardened runtime".to_string(),
        );
    }
    Ok(())
}

/// Execute one Apple release tool and return its combined diagnostic streams.
pub fn run_apple_command(command: &str, args: &[&str], label: &str) -> Result<String, String> {
    let result = std::process::Command::new(command)
        .args(args)
        .output()
        .map_err(|error| format!("desktop macOS signing: could not execute {label}: {error}"))?;
    let stdout = String::from_utf8_lossy(&result.stdout).to_string();
    let stderr = String::from_utf8_lossy(&result.stderr).to_string();
    if !result.status.success() {
        let diagnostic = format!("{stdout}{stderr}");
        let diagnostic = diagnostic.trim();
        let code = result
            .status
            .code()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "signal".to_string());
        return Err(format!(
            "desktop macOS signing: {label} exited with {code}{}",
            if diagnostic.is_empty() {
                String::new()
            } else {
                format!(": {diagnostic}")
            }
        ));
    }
    Ok(format!("{stdout}{stderr}"))
}

fn run_codesign(args: &[&str]) -> Result<String, String> {
    run_apple_command("/usr/bin/codesign", args, "codesign")
}

/// Sign one Mach-O file using the packaging-owned CSC_KEYCHAIN; missing setup rejects
/// before signing.
pub async fn sign_macos_runtime_code(
    path: &Path,
    identifier: &str,
    expected: &MacOSSigningIdentity,
    entitlements: Option<&Path>,
) -> Result<(), String> {
    let keychain = std::env::var("CSC_KEYCHAIN")
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or("desktop macOS signing: run through the package command to prepare the signing keychain")?;
    let mut args: Vec<String> = vec![
        "--force".to_string(),
        "--sign".to_string(),
        expected.signing_identity.clone(),
        "--keychain".to_string(),
        keychain,
        "--identifier".to_string(),
        identifier.to_string(),
        "--timestamp".to_string(),
        "--options".to_string(),
        "runtime".to_string(),
    ];
    if let Some(entitlements) = entitlements {
        args.push("--entitlements".to_string());
        args.push(entitlements.to_string_lossy().to_string());
    }
    args.push(path.to_string_lossy().to_string());
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_apple_command_async("/usr/bin/codesign", &arg_refs, "codesign").await?;
    Ok(())
}

async fn run_apple_command_async(
    command: &str,
    args: &[&str],
    label: &str,
) -> Result<String, String> {
    use dsh_prelude::tokio::process::Command;
    let result = Command::new(command)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|error| format!("desktop macOS signing: could not execute {label}: {error}"))?;
    let stdout = String::from_utf8_lossy(&result.stdout).to_string();
    let stderr = String::from_utf8_lossy(&result.stderr).to_string();
    if !result.status.success() {
        let diagnostic = format!("{stdout}{stderr}");
        let diagnostic = diagnostic.trim();
        let code = result
            .status
            .code()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "signal".to_string());
        return Err(format!(
            "desktop macOS signing: {label} exited with {code}{}",
            if diagnostic.is_empty() {
                String::new()
            } else {
                format!(": {diagnostic}")
            }
        ));
    }
    Ok(format!("{stdout}{stderr}"))
}

/// Verify one Mach-O file embedded in the runtime tree.
pub fn verify_macos_runtime_signature(
    path: &Path,
    expected: &MacOSSigningIdentity,
) -> Result<(), String> {
    let path_str = path.to_string_lossy().to_string();
    run_codesign(&["--verify", "--verbose=2", &path_str])?;
    let details = run_codesign(&["--display", "--verbose=4", &path_str])?;
    assert_macos_runtime_signature_details(&details, expected)
}

/// Verify the deep strict signature of one application bundle.
pub fn verify_macos_signature(
    app_path: &Path,
    expected: &MacOSSigningIdentity,
) -> Result<(), String> {
    let path_str = app_path.to_string_lossy().to_string();
    run_codesign(&["--verify", "--deep", "--strict", "--verbose=2", &path_str])?;
    let details = run_codesign(&["--display", "--verbose=4", &path_str])?;
    assert_macos_signature_details(&details, expected)
}

/// Verify an independently distributed application's signature, ticket, and Gatekeeper acceptance.
pub fn verify_macos_notarized_application(
    app_path: &Path,
    expected: &MacOSSigningIdentity,
) -> Result<(), String> {
    verify_macos_signature(app_path, expected)?;
    let path_str = app_path.to_string_lossy().to_string();
    run_apple_command(
        "/usr/bin/xcrun",
        &["stapler", "validate", &path_str],
        "stapler validate",
    )?;
    run_apple_command(
        "/usr/sbin/spctl",
        &["--assess", "--type", "execute", "--verbose=4", &path_str],
        "spctl",
    )?;
    Ok(())
}

/// Verify a disk image's code signature and Developer ID without requiring a notarization ticket.
pub fn verify_macos_disk_image_signature(
    disk_image_path: &Path,
    expected: &MacOSSigningIdentity,
) -> Result<(), String> {
    let path_str = disk_image_path.to_string_lossy().to_string();
    run_codesign(&["--verify", "--strict", "--verbose=2", &path_str])?;
    let details = run_codesign(&["--display", "--verbose=4", &path_str])?;
    assert_macos_signature_details(&details, expected)
}

/// Verify the release identity, stapled ticket, and Gatekeeper acceptance of one disk image.
pub fn verify_macos_disk_image(
    disk_image_path: &Path,
    expected: &MacOSSigningIdentity,
) -> Result<(), String> {
    verify_macos_disk_image_signature(disk_image_path, expected)?;
    let path_str = disk_image_path.to_string_lossy().to_string();
    run_apple_command(
        "/usr/bin/xcrun",
        &["stapler", "validate", &path_str],
        "stapler validate",
    )?;
    run_apple_command(
        "/usr/sbin/spctl",
        &["--assess", "--type", "install", "--verbose=4", &path_str],
        "spctl",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> MacOSSigningIdentity {
        MacOSSigningIdentity {
            signing_identity: "DeepSeek (TEAM)".to_string(),
            team_id: "TEAM".to_string(),
        }
    }

    #[test]
    fn details_require_authority_and_team() {
        let details = "Authority=Developer ID Application: DeepSeek (TEAM)\nTeamIdentifier=TEAM\n";
        assert!(assert_macos_signature_details(details, &identity()).is_ok());
        let missing = assert_macos_signature_details("Authority=Other\n", &identity()).unwrap_err();
        assert!(missing.contains("TeamIdentifier=TEAM"));
    }

    #[test]
    fn runtime_details_require_timestamp_and_hardened_runtime() {
        let base = "Authority=Developer ID Application: DeepSeek (TEAM)\nTeamIdentifier=TEAM\n";
        assert!(assert_macos_runtime_signature_details(base, &identity()).is_err());
        let full = format!("{base}Timestamp=2024-01-01\nflags=0x10000(runtime)\n");
        assert!(assert_macos_runtime_signature_details(&full, &identity()).is_ok());
        let no_runtime = format!("{base}Timestamp=2024-01-01\nflags=0x10000(none)\n");
        assert!(assert_macos_runtime_signature_details(&no_runtime, &identity()).is_err());
    }
}
