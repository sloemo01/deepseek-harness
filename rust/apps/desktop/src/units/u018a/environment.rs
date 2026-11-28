//! Environment, path, version, channel, and serializable-error behavior migrated
//! from the small Desktop runtime modules.

use std::{
    collections::HashMap,
    env,
    error::Error,
    fmt,
    path::{Component, Path, PathBuf},
};

use dsh_prelude::{
    anyhow::{Result, anyhow, bail, ensure},
    chrono::Local,
    serde::{Deserialize, Serialize},
    serde_json::Value,
};

/// Desktop client identity for one Platform account call.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct AccountClientMetadata {
    pub version: String,
    pub locale: String,
    pub timezone_offset_seconds: i64,
}

/// Read the client build version inlined by the Desktop build.
pub fn desktop_client_version() -> Result<String> {
    desktop_client_version_from(env::var("DSH_CLIENT_VERSION").ok().as_deref())
}

/// Environment-independent form of [`desktop_client_version`].
pub fn desktop_client_version_from(version: Option<&str>) -> Result<String> {
    match version {
        Some(version) if !version.is_empty() => Ok(version.to_owned()),
        _ => Err(anyhow!(
            "desktop account: this application build carries no DSH_CLIENT_VERSION"
        )),
    }
}

/// Sample the Desktop client identity for one Platform request.
pub fn desktop_client_metadata(locale: impl Into<String>) -> Result<AccountClientMetadata> {
    desktop_client_metadata_at(locale, Local::now().offset().local_minus_utc())
}

/// Time-source-independent metadata construction. `utc_offset_seconds` is positive east
/// of UTC, matching the corrected sign in the TypeScript implementation.
pub fn desktop_client_metadata_at(
    locale: impl Into<String>,
    utc_offset_seconds: i32,
) -> Result<AccountClientMetadata> {
    Ok(AccountClientMetadata {
        version: desktop_client_version()?,
        locale: locale.into(),
        timezone_offset_seconds: i64::from(utc_offset_seconds),
    })
}

fn javascript_number(value: &str) -> f64 {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return 0.0;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "infinity" || lower == "+infinity" {
        return f64::INFINITY;
    }
    if lower == "-infinity" {
        return f64::NEG_INFINITY;
    }
    for (prefix, radix) in [("0x", 16_u32), ("0b", 2_u32), ("0o", 8_u32)] {
        if let Some(digits) = lower.strip_prefix(prefix) {
            if digits.is_empty() {
                return f64::NAN;
            }
            let mut value = 0.0;
            for digit in digits.chars() {
                let Some(digit) = digit.to_digit(radix) else {
                    return f64::NAN;
                };
                value = value * f64::from(radix) + f64::from(digit);
            }
            return value;
        }
    }
    trimmed.parse().unwrap_or(f64::NAN)
}

/// Read a duration that a native timer accepts without the browser clamping range.
///
/// Environment values follow JavaScript `Number(...)` conversion because the oracle
/// accepts decimal whitespace-prefixed strings and hexadecimal numbers. The accepted
/// result is exactly the integer range 1000 through 2147483647.
pub fn resolve_duration_ms(
    environment: &HashMap<String, String>,
    name: &str,
    fallback: f64,
) -> Result<u64> {
    let value = environment
        .get(name)
        .map_or(fallback, |value| javascript_number(value));
    if !value.is_finite() || value.fract() != 0.0 || !(1_000.0..=2_147_483_647.0).contains(&value) {
        bail!("{name} must be an integer from 1000 through 2147483647");
    }
    Ok(value as u64)
}

/// Select the native runtime mode and the shell launcher used by package scripts.
///
/// The keys retain their wire/process names exactly. `bin` is prepended to the caller's
/// `PATH` even when that variable is absent, preserving the trailing delimiter produced
/// by the TypeScript implementation.
pub fn desktop_node_environment(
    executable: impl Into<String>,
    bin: Option<&str>,
    environment: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut output = environment.clone();
    output.insert("ELECTRON_RUN_AS_NODE".into(), "1".into());
    if let Some(bin) = bin {
        output.insert("DSH_DESKTOP_NODE_EXECUTABLE".into(), executable.into());
        let delimiter = if cfg!(windows) { ';' } else { ':' };
        output.insert(
            "PATH".into(),
            format!(
                "{bin}{delimiter}{}",
                environment.get("PATH").map_or("", String::as_str)
            ),
        );
    }
    output
}

fn normalize_absolute(path: &Path) -> PathBuf {
    let mut output = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !output.pop() && output.as_os_str().is_empty() {
                    output.push("..");
                }
            }
            other => output.push(other.as_os_str()),
        }
    }
    output
}

/// Expand the supported `~`, `~/`, and `~\` home prefixes used by the Harness path package.
pub fn expand_home_path(path: &str) -> PathBuf {
    let home = home_directory();
    if path == "~" {
        home
    } else if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else if let Some(rest) = path.strip_prefix("~\\") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    }
}

fn home_directory() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(profile) = env::var_os("USERPROFILE") {
            return PathBuf::from(profile);
        }
        let drive = env::var_os("HOMEDRIVE").unwrap_or_default();
        let path = env::var_os("HOMEPATH").unwrap_or_default();
        let mut joined = PathBuf::from(drive);
        joined.push(path);
        if !joined.as_os_str().is_empty() {
            return joined;
        }
    }
    #[cfg(not(windows))]
    if let Some(home) = env::var_os("HOME") {
        return PathBuf::from(home);
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
}

fn absolutize(path: PathBuf) -> PathBuf {
    let absolute = if path.is_absolute() {
        path
    } else {
        env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    normalize_absolute(&absolute)
}

/// Resolve the shared Harness home: explicit configuration, nonblank `$DSH_HOME`, then `~/.dsh`.
pub fn resolve_dsh_home(
    configured: Option<&str>,
    environment: &HashMap<String, String>,
) -> PathBuf {
    let selected = configured
        .map(str::to_owned)
        .or_else(|| {
            environment
                .get("DSH_HOME")
                .filter(|value| !value.trim().is_empty())
                .cloned()
        })
        .unwrap_or_else(|| home_directory().join(".dsh").to_string_lossy().into_owned());
    absolutize(expand_home_path(&selected))
}

/// Stable desktop installation paths under the shared Harness home.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopPaths {
    pub profile: PathBuf,
    pub lock: PathBuf,
}

/// Resolve every desktop-owned path without changing the shared data roots.
pub fn resolve_desktop_paths(dsh_home: impl AsRef<Path>) -> DesktopPaths {
    let profile = dsh_home.as_ref().join("profiles").join("desktop");
    DesktopPaths {
        lock: profile.join("lock"),
        profile,
    }
}

/// Installer-owned channel, independent of release version and upload environment.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopUpdateChannel {
    Nightly,
    Stable,
}

impl DesktopUpdateChannel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Nightly => "nightly",
            Self::Stable => "stable",
        }
    }
}

/// Read the packaged channel; older manifests retain their existing nightly behavior.
pub fn desktop_update_channel(manifest: &Value) -> Result<DesktopUpdateChannel> {
    ensure!(
        manifest.is_object(),
        "desktop update: invalid application manifest"
    );
    let Some(channel) = manifest.get("dshDesktopUpdateChannel") else {
        return Ok(DesktopUpdateChannel::Nightly);
    };
    match channel.as_str() {
        Some("nightly") => Ok(DesktopUpdateChannel::Nightly),
        Some("stable") => Ok(DesktopUpdateChannel::Stable),
        _ => bail!("desktop update: invalid packaged channel"),
    }
}

/// Serializable Desktop failure diagnostics.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopErrorState {
    pub phase: DesktopErrorPhase,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename = "error", crate = "dsh_prelude::serde")]
pub enum DesktopErrorPhase {
    Error,
}

/// Error type used when a native operation intentionally represents JavaScript's
/// `AggregateError` shape.
#[derive(Debug)]
pub struct AggregateDesktopError {
    message: String,
    errors: Vec<Box<dyn Error + Send + Sync>>,
}

impl AggregateDesktopError {
    pub fn new(message: impl Into<String>, errors: Vec<Box<dyn Error + Send + Sync>>) -> Self {
        Self {
            message: message.into(),
            errors,
        }
    }
}

impl fmt::Display for AggregateDesktopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for AggregateDesktopError {}

fn error_state_message(error: &(dyn Error + 'static)) -> String {
    if let Some(aggregate) = error.downcast_ref::<AggregateDesktopError>() {
        let mut parts = vec![aggregate.message.clone()];
        parts.extend(
            aggregate
                .errors
                .iter()
                .map(|error| error_state_message(error.as_ref())),
        );
        parts.join("\n")
    } else {
        error.to_string()
    }
}

/// Preserve nested diagnostics when sending failures to a native view.
pub fn desktop_error_state(error: &(dyn Error + 'static)) -> DesktopErrorState {
    DesktopErrorState {
        phase: DesktopErrorPhase::Error,
        message: error_state_message(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn duration_validation_matches_javascript_number_conversion() {
        let mut env = HashMap::new();
        assert_eq!(resolve_duration_ms(&env, "X", 1_000.0).unwrap(), 1_000);
        env.insert("X".into(), " 2147483647 ".into());
        assert_eq!(
            resolve_duration_ms(&env, "X", 1_000.0).unwrap(),
            2_147_483_647
        );
        env.insert("X".into(), "0b1111101000".into());
        assert_eq!(resolve_duration_ms(&env, "X", 1_000.0).unwrap(), 1_000);
        env.insert("X".into(), "0x3e8".into());
        assert_eq!(resolve_duration_ms(&env, "X", 1_000.0).unwrap(), 1_000);
        env.insert("X".into(), "+0x3e8".into());
        assert!(resolve_duration_ms(&env, "X", 1_000.0).is_err());
        env.insert("X".into(), "999".into());
        assert!(resolve_duration_ms(&env, "X", 1_000.0).is_err());
        env.insert("X".into(), "".into());
        assert!(resolve_duration_ms(&env, "X", 1_000.0).is_err());
    }

    #[test]
    fn update_channel_defaults_and_rejects_invalid_values() {
        assert_eq!(
            desktop_update_channel(&json!({})).unwrap(),
            DesktopUpdateChannel::Nightly
        );
        assert_eq!(
            desktop_update_channel(&json!({"dshDesktopUpdateChannel":"stable"})).unwrap(),
            DesktopUpdateChannel::Stable
        );
        assert!(desktop_update_channel(&json!(null)).is_err());
        assert!(desktop_update_channel(&json!({"dshDesktopUpdateChannel":"beta"})).is_err());
    }

    #[test]
    fn desktop_paths_match_layout() {
        let paths = resolve_desktop_paths("/home/user/.dsh");
        assert_eq!(
            paths.profile,
            PathBuf::from("/home/user/.dsh/profiles/desktop")
        );
        assert_eq!(
            paths.lock,
            PathBuf::from("/home/user/.dsh/profiles/desktop/lock")
        );
    }
}
