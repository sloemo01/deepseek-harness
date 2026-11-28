//! Boot-free profile composition dump layer ordering and rendering helpers.

use std::path::{Path, PathBuf};

use dsh_prelude::serde_json::Value;

use crate::units::u019a::profile_boot::{Profile, home_patch_path};

/// One labeled source layer in a config dump.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigDumpLayer {
    pub label: String,
    pub patches: Value,
}

/// Read-order decision shared by YAML and schema dumps. File loading remains
/// with the app-boot integration; this function supplies exact ordering and
/// default-only omission semantics.
pub fn collect_config_dump_layers(
    loaded: &Profile,
    default_only: bool,
    patches: &[String],
    cwd: &Path,
    home: &Path,
    mut load_layer: impl FnMut(&Path) -> Option<Value>,
) -> Vec<ConfigDumpLayer> {
    let mut layers = loaded
        .layers
        .iter()
        .filter_map(|layer| {
            load_layer(&layer.patch_path).map(|patches| ConfigDumpLayer {
                label: layer.package_name.clone(),
                patches,
            })
        })
        .collect::<Vec<_>>();
    if default_only {
        return layers;
    }
    if loaded.patch_path.exists() {
        if let Some(value) = load_layer(&loaded.patch_path) {
            layers.push(ConfigDumpLayer {
                label: loaded.patch_path.display().to_string(),
                patches: value,
            });
        }
    }
    let home_patch = home_patch_path(home);
    if let Some(value) = load_layer(&home_patch) {
        layers.push(ConfigDumpLayer {
            label: home_patch.display().to_string(),
            patches: value,
        });
    }
    for file in patches {
        let path = PathBuf::from(file);
        let absolute = if path.is_absolute() {
            path
        } else {
            cwd.join(path)
        };
        if let Some(value) = load_layer(&absolute) {
            layers.push(ConfigDumpLayer {
                label: absolute.display().to_string(),
                patches: value,
            });
        }
    }
    layers
}

/// Render a deterministic dump with comments naming each source file/layer.
/// Composition itself belongs to the Include patch algorithm owner; this
/// native fallback exposes layer boundaries without evaluating `!!js`.
pub fn render_config_dump(root_config: &Path, layers: &[ConfigDumpLayer]) -> String {
    let mut output = format!(
        "# Composed dsh profile rooted at {}\n# This boot-free dump never evaluates !!js expressions.\n",
        root_config.display()
    );
    for layer in layers {
        output.push_str(&format!("\n# layer: {}\n", layer.label));
        output.push_str(
            &dsh_prelude::serde_json::to_string_pretty(&layer.patches)
                .unwrap_or_else(|_| "null".into()),
        );
        output.push('\n');
    }
    output
}

/// Schema diagnostic line policy: location is bracketed only when present.
pub fn schema_diagnostic_line(
    name: &str,
    level: &str,
    path: Option<&str>,
    message: &str,
) -> String {
    let location = path.map_or(String::new(), |path| format!(" [{path}]"));
    format!("{name}: {level}:{location} {message}\n")
}

/// Whether schema generation failed completeness and must set exit code 1.
pub fn schema_exit_code(complete: bool) -> i32 {
    if complete { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_location_is_optional() {
        assert_eq!(
            schema_diagnostic_line("dsh", "warning", None, "x"),
            "dsh: warning: x\n"
        );
        assert_eq!(
            schema_diagnostic_line("dsh", "error", Some("p"), "x"),
            "dsh: error: [p] x\n"
        );
    }
}
