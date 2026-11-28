//! Rust port of `packages/util/launch-environment` (unit `u078a`).
//!
//! Immutable launch-time environment snapshot that records which layer
//! supplied each value. Harness consumers resolve through it instead of a
//! flattened `process.env`; launchers may still materialize accepted values
//! for config expressions and third-party libraries.

use std::collections::HashMap;

/// Which layer supplied a value, from most to least trusted: the environment
/// this process inherited, the invoking directory's `.env`, the Harness
/// home's `.env`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LaunchEnvironmentSource {
    /// The environment this process inherited.
    Process,
    /// The invoking directory's `.env`.
    ProjectEnv,
    /// The Harness home's `.env`.
    UserEnv,
}

/// Layer order, most trusted first.
const SOURCE_ORDER: [LaunchEnvironmentSource; 3] = [
    LaunchEnvironmentSource::Process,
    LaunchEnvironmentSource::ProjectEnv,
    LaunchEnvironmentSource::UserEnv,
];

impl LaunchEnvironmentSource {
    /// The TypeScript wire spelling of this layer.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Process => "process",
            Self::ProjectEnv => "project-env",
            Self::UserEnv => "user-env",
        }
    }
}

/// One resolved variable and the layer it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchEnvironmentEntry {
    /// The value as the layer supplied it; may be empty, which each owner
    /// judges for itself.
    pub value: String,
    /// The layer that supplied it.
    pub source: LaunchEnvironmentSource,
    /// Absolute path of the file that supplied it; absent for `process`.
    pub path: Option<String>,
}

/// One layer's raw contents, as [`create_launch_environment_snapshot`]
/// receives them.
pub struct LaunchEnvironmentLayerInput {
    /// The layer these values belong to.
    pub source: LaunchEnvironmentSource,
    /// Absolute path of the file behind this layer; omit for `process`.
    pub path: Option<String>,
    /// The layer's variables.
    pub values: HashMap<String, String>,
}

/// The map key one variable name resolves under. Windows treats environment
/// names case-insensitively; every other platform does not.
fn lookup_key(name: &str) -> String {
    if cfg!(windows) {
        name.to_uppercase()
    } else {
        name.to_string()
    }
}

struct Layer {
    path: Option<String>,
    values: HashMap<String, String>,
}

/// The frozen environment of one launch. Construct through
/// [`create_launch_environment_snapshot`]; nothing mutates it afterwards, so
/// a later `chdir`, workspace switch, or resumed session observes the same
/// values a consumer resolved at boot.
pub struct LaunchEnvironmentSnapshot {
    by_source: HashMap<LaunchEnvironmentSource, Layer>,
}

impl LaunchEnvironmentSnapshot {
    /// Resolve one name across every layer, most trusted first.
    pub fn get(&self, name: &str) -> Option<LaunchEnvironmentEntry> {
        self.get_from(name, &SOURCE_ORDER)
    }

    /// Resolve one name only from `sources`, retaining canonical trust order;
    /// omitted layers are unreachable.
    pub fn get_from(
        &self,
        name: &str,
        sources: &[LaunchEnvironmentSource],
    ) -> Option<LaunchEnvironmentEntry> {
        let key = lookup_key(name);
        for source in SOURCE_ORDER {
            if !sources.contains(&source) {
                continue;
            }
            let Some(layer) = self.by_source.get(&source) else {
                continue;
            };
            let Some(value) = layer.values.get(&key) else {
                continue;
            };
            return Some(LaunchEnvironmentEntry {
                value: value.clone(),
                source,
                path: layer.path.clone(),
            });
        }
        None
    }
}

/// Build the snapshot from each layer's contents. Layers may arrive in any
/// order; the result searches them by canonical trust order.
pub fn create_launch_environment_snapshot(
    layers: Vec<LaunchEnvironmentLayerInput>,
) -> LaunchEnvironmentSnapshot {
    // Copy every layer so later mutations cannot change the snapshot. Fold
    // names on Windows so case variants cannot split precedence.
    let mut by_source = HashMap::new();
    for layer in layers {
        by_source.insert(
            layer.source,
            Layer {
                path: layer.path,
                values: layer
                    .values
                    .into_iter()
                    .map(|(name, value)| (lookup_key(&name), value))
                    .collect(),
            },
        );
    }
    LaunchEnvironmentSnapshot { by_source }
}

/// Snapshot of the inherited environment as the sole layer — the fallback
/// when the host provided none, matching `launchEnvironmentOf` without a
/// booted composition.
pub fn process_environment_snapshot() -> LaunchEnvironmentSnapshot {
    create_launch_environment_snapshot(vec![LaunchEnvironmentLayerInput {
        source: LaunchEnvironmentSource::Process,
        path: None,
        values: std::env::vars().collect(),
    }])
}

/// Detect SSH from non-empty SSH_CONNECTION or SSH_TTY inherited at launch.
/// Project and user `.env` values never establish an SSH session.
pub fn launched_through_ssh(environment: &LaunchEnvironmentSnapshot) -> bool {
    ["SSH_CONNECTION", "SSH_TTY"].iter().any(|name| {
        environment
            .get_from(name, &[LaunchEnvironmentSource::Process])
            .is_some_and(|entry| !entry.value.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(
        source: LaunchEnvironmentSource,
        entries: &[(&str, &str)],
    ) -> LaunchEnvironmentLayerInput {
        LaunchEnvironmentLayerInput {
            source,
            path: None,
            values: entries
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[test]
    fn resolves_in_canonical_trust_order() {
        let snapshot = create_launch_environment_snapshot(vec![
            layer(LaunchEnvironmentSource::UserEnv, &[("X", "user")]),
            layer(LaunchEnvironmentSource::Process, &[("X", "process")]),
            layer(LaunchEnvironmentSource::ProjectEnv, &[("X", "project")]),
        ]);
        assert_eq!(snapshot.get("X").unwrap().value, "process");
        let without_process = snapshot.get_from(
            "X",
            &[
                LaunchEnvironmentSource::ProjectEnv,
                LaunchEnvironmentSource::UserEnv,
            ],
        );
        assert_eq!(without_process.unwrap().value, "project");
        assert_eq!(snapshot.get("MISSING"), None);
    }

    #[test]
    fn get_from_never_reaches_omitted_layers() {
        let snapshot = create_launch_environment_snapshot(vec![layer(
            LaunchEnvironmentSource::Process,
            &[("SECRET", "yes")],
        )]);
        assert!(
            snapshot
                .get_from("SECRET", &[LaunchEnvironmentSource::UserEnv])
                .is_none()
        );
    }

    #[test]
    fn ssh_detection_reads_only_the_process_layer() {
        let mut values = HashMap::new();
        values.insert("SSH_TTY".to_string(), "/dev/pts/1".to_string());
        let snapshot = create_launch_environment_snapshot(vec![
            LaunchEnvironmentLayerInput {
                source: LaunchEnvironmentSource::ProjectEnv,
                path: Some("/proj/.env".into()),
                values,
            },
        ]);
        assert!(!launched_through_ssh(&snapshot));

        let snapshot = create_launch_environment_snapshot(vec![layer(
            LaunchEnvironmentSource::Process,
            &[("SSH_CONNECTION", "10.0.0.1")],
        )]);
        assert!(launched_through_ssh(&snapshot));
    }
}
