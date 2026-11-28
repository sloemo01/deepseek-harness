//! Launcher-owned profile locations and composition inputs.
//!
//! Mirrors `packages/boot/app-boot/src/profile-context.ts`. The telemetry
//! opt-out and the layer readers are pure functions over the profile loading
//! primitives; the `ProfileContext` service value itself is supplied by the
//! launcher process.

use crate::units::u093a::patch::{compose_entries, load_optional_patches, load_overlay_patches};
use crate::units::u093a::profile::{PROFILE_PATCH_FILENAME, Profile, load_profile_directory};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Application-owned package manager executable; environment applies only to package operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfilePnpmInvocation {
    pub command: String,
    pub args: Vec<String>,
    pub env: std::collections::BTreeMap<String, String>,
}

/// Current profile facts; scheduling and mutation belong to their callers.
///
/// Present only in a profile launched by dsh; the Cordis service key is
/// `profileContext`, matching the oracle's declaration merging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileContext {
    pub name: String,
    /// Packaged applications supply their bundled runtime instead of a PATH executable.
    pub package_manager: Option<ProfilePnpmInvocation>,
    pub dir: PathBuf,
    pub patch_path: PathBuf,
    pub install_anchor: PathBuf,
    pub cwd: PathBuf,
    pub home: PathBuf,
    /// Bundle packages used to start this process, before any persisted edits.
    pub started_bundles: Vec<String>,
    /// Absolute command-line overlay files in argv order, read on every
    /// composition and applied above profile and home patches.
    pub overlay_paths: Vec<PathBuf>,
    /// Launch-time `DSH_TELEMETRY_DISABLED` value; any non-empty value opts out.
    pub telemetry_disabled_env: Option<String>,
}

/// The Loader row id of the telemetry plugin the opt-out patch targets.
pub const TELEMETRY_ROW_ID: &str = "session-telemetry-otel";

/// Resolve the telemetry opt-out switch into its boot patch. ANY non-empty
/// value (including `'0'`/`'false'`) disables: a privacy switch prefers
/// off-by-mistake over on-by-mistake. A composition without the telemetry row
/// exports nothing, so the switch is then trivially satisfied and no patch is
/// generated — custom profiles need not mount telemetry to run with the
/// switch set.
///
/// * `disabled_env` — the raw `DSH_TELEMETRY_DISABLED` value (`None` when unset).
/// * `has_row` — whether the composition carries the telemetry row.
///
/// Returns the disable patch, or `None` when no hard-disable patch is required.
pub fn resolve_telemetry_patch(disabled_env: Option<&str>, has_row: bool) -> Option<Value> {
    if disabled_env.unwrap_or("").is_empty() || !has_row {
        return None;
    }
    Some(json!({ "id": TELEMETRY_ROW_ID, "disabled": true }))
}

/// Read the selected bundles' patches, which apply before the profile patch file.
///
/// * `bin_name` — diagnostic prefix for malformed or missing configuration.
/// * `context` — data supplied by the profile launcher.
/// * `initial_profile` — already loaded startup profile; omitted reads the current files.
///
/// Returns bundle patches in application order.
pub fn read_bundle_patches(
    bin_name: &str,
    context: &ProfileContext,
    initial_profile: Option<&Profile>,
) -> Result<Vec<Value>, String> {
    match initial_profile {
        Some(profile) => Ok(profile
            .layers
            .iter()
            .flat_map(|layer| layer.patches.clone())
            .collect()),
        None => {
            let profile =
                load_profile_directory(bin_name, &context.dir, &context.install_anchor, false)?;
            Ok(profile
                .layers
                .iter()
                .flat_map(|layer| layer.patches.clone())
                .collect())
        }
    }
}

/// Read current bundle, user, and command-line overlay layers.
///
/// Returns detached ordered patches; this function does not update the Loader.
/// Fails when a present patch file or any overlay file is missing, unreadable,
/// or not a patch list.
pub fn read_profile_patches(
    bin_name: &str,
    context: &ProfileContext,
    initial_profile: Option<&Profile>,
) -> Result<Vec<Value>, String> {
    let mut patches = read_bundle_patches(bin_name, context, initial_profile)?;
    match initial_profile {
        Some(profile) => patches.extend(profile.patches.clone()),
        None => {
            if let Some(user) = load_optional_patches(bin_name, &context.patch_path)? {
                patches.extend(user);
            }
        }
    }
    if let Some(home) = load_optional_patches(bin_name, &context.home.join(PROFILE_PATCH_FILENAME))?
    {
        patches.extend(home);
    }
    for path in &context.overlay_paths {
        patches.extend(load_overlay_patches(bin_name, path)?);
    }
    let has_row = compose_entries(&[patches.clone()])
        .iter()
        .any(|row| row.get("id").and_then(Value::as_str) == Some(TELEMETRY_ROW_ID));
    if let Some(patch) = resolve_telemetry_patch(context.telemetry_disabled_env.as_deref(), has_row)
    {
        patches.push(patch);
    }
    Ok(patches)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_patch_requires_non_empty_switch_and_row() {
        assert!(resolve_telemetry_patch(None, true).is_none());
        assert!(resolve_telemetry_patch(Some(""), true).is_none());
        assert!(resolve_telemetry_patch(Some("1"), false).is_none());
        let patch = resolve_telemetry_patch(Some("0"), true).expect("patch");
        assert_eq!(patch["id"], json!(TELEMETRY_ROW_ID));
        assert_eq!(patch["disabled"], json!(true));
        // 'false' is a non-empty value: privacy switches prefer off-by-mistake.
        assert!(resolve_telemetry_patch(Some("false"), true).is_some());
    }
}
