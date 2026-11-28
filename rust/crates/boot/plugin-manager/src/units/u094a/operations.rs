//! Shared profile package operations and operation-state decisions.

use serde_json::Value;

pub fn node_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        platform => platform,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileSnapshot {
    pub dir: std::path::PathBuf,
    pub manifest: Value,
    pub bundles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleActivationDecision {
    Activate(String),
    KeepSelected(String),
    PlainDependency(String),
    Unsupported(String),
}

/// Decide whether a newly installed direct dependency becomes a selected bundle.
pub fn decide_bundle_activation(
    name: &str,
    is_new_dependency: bool,
    selected: &[String],
    bundle_metadata: Option<&Value>,
    platforms_supported: bool,
) -> BundleActivationDecision {
    if selected.iter().any(|selected| selected == name) {
        return BundleActivationDecision::KeepSelected(name.into());
    }
    if !bundle_metadata
        .and_then(|manifest| manifest.pointer("/dsh/bundle"))
        .is_some()
    {
        return BundleActivationDecision::PlainDependency(name.into());
    }
    if !platforms_supported {
        return BundleActivationDecision::Unsupported(name.into());
    }
    if is_new_dependency {
        BundleActivationDecision::Activate(name.into())
    } else {
        BundleActivationDecision::KeepSelected(name.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerFailure {
    Startup(String),
    StartupRequired {
        startup_code: String,
        detail: String,
    },
    Operation {
        operation: String,
        detail: String,
    },
}

pub fn operation_error(operation: &str, error: &dyn std::fmt::Display) -> ManagerFailure {
    ManagerFailure::Operation {
        operation: operation.into(),
        detail: error.to_string(),
    }
}

#[derive(Debug, Clone, Default)]
pub struct PluginManagerState {
    pub registries: Option<super::registry::PluginRegistries>,
    pub snapshots: Vec<ProfileSnapshot>,
    pub running: bool,
}

impl PluginManagerState {
    pub fn new(registries: super::registry::PluginRegistries) -> Self {
        Self {
            registries: Some(registries),
            snapshots: Vec::new(),
            running: false,
        }
    }

    pub fn require_running(&self) -> Result<(), ManagerFailure> {
        if self.running {
            Ok(())
        } else {
            Err(ManagerFailure::Startup(
                "plugin manager is not running".into(),
            ))
        }
    }

    pub fn snapshot(&self, dir: &std::path::Path) -> Option<&ProfileSnapshot> {
        self.snapshots.iter().find(|snapshot| snapshot.dir == dir)
    }
}

/// Resolve relative `file:`/`link:` specs against the caller's directory, never the profile.
pub fn anchor_path_spec(argument: &str, cwd: &std::path::Path) -> String {
    let (prefix, path) = argument
        .strip_prefix("file:")
        .map(|rest| ("file:", rest))
        .or_else(|| argument.strip_prefix("link:").map(|rest| ("link:", rest)))
        .unwrap_or(("", argument));
    if path != "."
        && path != ".."
        && !path.starts_with("./")
        && !path.starts_with("../")
        && !path.starts_with(".\\")
        && !path.starts_with("..\\")
    {
        return argument.to_owned();
    }
    let joined = cwd.join(path);
    let mut normalized = std::path::PathBuf::new();
    for component in joined.components() {
        match component {
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            std::path::Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    format!("{}{}", prefix, normalized.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn activation_matches_dependency_shape() {
        assert!(matches!(
            decide_bundle_activation("x", true, &[], None, true),
            BundleActivationDecision::PlainDependency(_)
        ));
        assert!(matches!(
            decide_bundle_activation(
                "x",
                true,
                &[],
                Some(&serde_json::json!({"dsh":{"bundle":{}}})),
                false
            ),
            BundleActivationDecision::Unsupported(_)
        ));
        assert!(matches!(
            decide_bundle_activation(
                "x",
                true,
                &[],
                Some(&serde_json::json!({"dsh":{"bundle":{}}})),
                true
            ),
            BundleActivationDecision::Activate(_)
        ));
    }

    #[test]
    fn anchors_relative_path_specs() {
        assert_eq!(
            anchor_path_spec("file:../x", std::path::Path::new("/a/b")),
            "file:/a/x"
        );
        assert_eq!(
            anchor_path_spec("name", std::path::Path::new("/a/b")),
            "name"
        );
    }
}
