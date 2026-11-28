//! Runtime resource resolution and small shell environment helpers from `main.ts`.

use std::{collections::HashMap, path::PathBuf};
use url::Url;

/// Executable and package-manager locations passed to project and Host launchers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeResources {
    pub node_bin: PathBuf,
    pub node: PathBuf,
    pub pnpm: PathBuf,
    pub dsh: PathBuf,
}

/// Native application facts needed while resolving runtime resources.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeLocation {
    pub packaged: bool,
    pub app_path: PathBuf,
    pub resources_path: PathBuf,
    pub exec_path: PathBuf,
}

/// Resolve runtime locations exactly as the Electron shell does for packaged
/// and unpackaged launches. Empty override values are significant because the
/// oracle uses nullish coalescing rather than truthiness.
pub fn runtime_resources(
    location: &RuntimeLocation,
    environment: &HashMap<String, String>,
) -> RuntimeResources {
    let development = !location.packaged;
    let node = location.exec_path.clone();
    let node_bin = if development {
        location.app_path.join("scripts").join("node-bin")
    } else {
        location.resources_path.join("runtime").join("bin")
    };
    let pnpm = environment
        .get("DSH_DESKTOP_PNPM_ENTRY")
        .filter(|_| development)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            if development {
                location
                    .app_path
                    .join("node_modules")
                    .join("pnpm")
                    .join("bin")
                    .join("pnpm.mjs")
            } else {
                location
                    .resources_path
                    .join("runtime")
                    .join("primary-runtime")
                    .join("dependencies")
                    .join("pnpm")
                    .join("bin")
                    .join("pnpm.mjs")
            }
        });
    let dsh = environment
        .get("DSH_DESKTOP_DSH_DIR")
        .filter(|_| development)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            if development {
                location
                    .app_path
                    .join(".desktop-build")
                    .join("development")
                    .join("project")
            } else {
                location.app_path.join("dsh")
            }
        });
    RuntimeResources {
        node,
        node_bin,
        pnpm,
        dsh,
    }
}

/// Read the required development primary-runtime directory.
pub fn development_primary_runtime(
    environment: &HashMap<String, String>,
) -> Result<PathBuf, DevelopmentEnvironmentError> {
    match environment.get("DSH_DESKTOP_PRIMARY_RUNTIME_DIR") {
        Some(directory) if !directory.is_empty() => Ok(PathBuf::from(directory)),
        _ => Err(DevelopmentEnvironmentError::MissingPrimaryRuntime),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DevelopmentEnvironmentError {
    MissingPrimaryRuntime,
    InvalidHostInspectPort,
}

impl std::fmt::Display for DevelopmentEnvironmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingPrimaryRuntime => f.write_str(
                "dsh desktop: DSH_DESKTOP_PRIMARY_RUNTIME_DIR is required for an unpackaged launch",
            ),
            Self::InvalidHostInspectPort => f.write_str(
                "dsh desktop: DSH_DESKTOP_HOST_INSPECT_PORT must be an integer from 1 through 65535",
            ),
        }
    }
}

impl std::error::Error for DevelopmentEnvironmentError {}

fn js_number(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some(0.0);
    }
    let negative = trimmed.starts_with('-');
    let digits = trimmed
        .strip_prefix('-')
        .or_else(|| trimmed.strip_prefix('+'))
        .unwrap_or(trimmed);
    if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
        && !hex.is_empty()
        && hex.chars().all(|character| character.is_ascii_hexdigit())
    {
        return u64::from_str_radix(hex, 16).ok().map(|value| {
            if negative {
                -(value as f64)
            } else {
                value as f64
            }
        });
    }
    trimmed.parse::<f64>().ok()
}

/// Parse the optional Host inspect port. JavaScript `Number` accepts decimal
/// forms such as `1.0`; only safe integers in the TCP port range survive.
pub fn development_host_inspect_port(
    enabled: bool,
    environment: &HashMap<String, String>,
) -> Result<Option<u16>, DevelopmentEnvironmentError> {
    let Some(configured) = environment.get("DSH_DESKTOP_HOST_INSPECT_PORT") else {
        return Ok(None);
    };
    if !enabled || configured.is_empty() {
        return Ok(None);
    }
    let port = js_number(configured).filter(|value| value.is_finite() && value.fract() == 0.0);
    match port {
        Some(value) if (1.0..=65_535.0).contains(&value) => Ok(Some(value as u16)),
        _ => Err(DevelopmentEnvironmentError::InvalidHostInspectPort),
    }
}

/// Opaque chrome fallback matching the built-in sidebar palette.
pub fn chrome_fallback_fill(dark: bool) -> &'static str {
    if dark { "#1b1b1c" } else { "#f9fafb" }
}

/// Add the effective Desktop palette to a Platform authorization URL.
pub fn platform_login_url(authorize_url: &str, dark: bool) -> Result<String, url::ParseError> {
    let mut url = Url::parse(authorize_url)?;
    let theme = if dark { "dark" } else { "light" };
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    if let Some(first) = pairs.iter().position(|(name, _)| name == "theme") {
        pairs[first].1 = theme.into();
        let mut seen = false;
        pairs.retain(|(name, _)| {
            if name != "theme" {
                return true;
            }
            let keep = !seen;
            seen = true;
            keep
        });
    } else {
        pairs.push(("theme".into(), theme.into()));
    }
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish();
    url.set_query(Some(&query));
    Ok(url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location(packaged: bool) -> RuntimeLocation {
        RuntimeLocation {
            packaged,
            app_path: PathBuf::from("/app"),
            resources_path: PathBuf::from("/resources"),
            exec_path: PathBuf::from("/node"),
        }
    }

    #[test]
    fn runtime_resources_follow_packaging_and_exact_empty_overrides() {
        let resources = runtime_resources(&location(false), &HashMap::new());
        assert_eq!(resources.node, PathBuf::from("/node"));
        assert_eq!(resources.node_bin, PathBuf::from("/app/scripts/node-bin"));
        assert_eq!(
            resources.pnpm,
            PathBuf::from("/app/node_modules/pnpm/bin/pnpm.mjs")
        );
        assert_eq!(
            resources.dsh,
            PathBuf::from("/app/.desktop-build/development/project")
        );

        let environment = HashMap::from([
            ("DSH_DESKTOP_PNPM_ENTRY".to_string(), String::new()),
            ("DSH_DESKTOP_DSH_DIR".to_string(), "/custom-dsh".to_string()),
        ]);
        let resources = runtime_resources(&location(false), &environment);
        assert_eq!(resources.pnpm, PathBuf::new());
        assert_eq!(resources.dsh, PathBuf::from("/custom-dsh"));

        let resources = runtime_resources(&location(true), &environment);
        assert_eq!(
            resources.pnpm,
            PathBuf::from("/resources/runtime/primary-runtime/dependencies/pnpm/bin/pnpm.mjs")
        );
        assert_eq!(resources.dsh, PathBuf::from("/app/dsh"));
    }

    #[test]
    fn development_environment_validation_matches_launch_errors() {
        assert_eq!(
            development_primary_runtime(&HashMap::new()).unwrap_err(),
            DevelopmentEnvironmentError::MissingPrimaryRuntime
        );
        let environment = HashMap::from([(
            "DSH_DESKTOP_PRIMARY_RUNTIME_DIR".to_string(),
            "/primary".to_string(),
        )]);
        assert_eq!(
            development_primary_runtime(&environment).unwrap(),
            PathBuf::from("/primary")
        );

        let inspect = |value| {
            development_host_inspect_port(
                true,
                &HashMap::from([(
                    "DSH_DESKTOP_HOST_INSPECT_PORT".to_string(),
                    value.to_string(),
                )]),
            )
        };
        assert_eq!(inspect("9229").unwrap(), Some(9229));
        assert_eq!(inspect("1.0").unwrap(), Some(1));
        assert_eq!(inspect("0x10").unwrap(), Some(16));
        assert!(inspect("0").is_err());
        assert!(inspect("65536").is_err());
        assert!(inspect("1.5").is_err());
        assert!(inspect("nope").is_err());
        assert_eq!(
            development_host_inspect_port(
                false,
                &HashMap::from([(
                    "DSH_DESKTOP_HOST_INSPECT_PORT".to_string(),
                    "bad".to_string()
                )])
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn chrome_and_login_urls_follow_the_effective_palette() {
        assert_eq!(chrome_fallback_fill(true), "#1b1b1c");
        assert_eq!(chrome_fallback_fill(false), "#f9fafb");
        assert_eq!(
            platform_login_url("https://platform.example/auth?next=%2F", true).unwrap(),
            "https://platform.example/auth?next=%2F&theme=dark"
        );
        assert_eq!(
            platform_login_url("https://platform.example/auth?theme=dark", false).unwrap(),
            "https://platform.example/auth?theme=light"
        );
    }
}
