//! Immutable launch-time environment snapshot recording which layer supplied
//! each value.

use std::collections::HashMap;

/// Which layer supplied a value, from most to least trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LaunchEnvironmentSource {
    Process,
    ProjectEnv,
    UserEnv,
}

impl LaunchEnvironmentSource {
    pub const ORDER: [Self; 3] = [Self::Process, Self::ProjectEnv, Self::UserEnv];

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
    /// The value as the layer supplied it; may be empty.
    pub value: String,
    /// The layer that supplied it.
    pub source: LaunchEnvironmentSource,
    /// Absolute path of the file that supplied it; absent for `process`.
    pub path: Option<String>,
}

/// One layer's raw contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchEnvironmentLayerInput {
    pub source: LaunchEnvironmentSource,
    /// Absolute path of the file behind this layer; omit for `process`.
    pub path: Option<String>,
    pub values: HashMap<String, String>,
}

fn lookup_key(name: &str) -> String {
    if cfg!(windows) {
        name.to_ascii_uppercase()
    } else {
        name.to_string()
    }
}

#[derive(Debug, Clone)]
struct Layer {
    path: Option<String>,
    values: HashMap<String, String>,
}

/// The immutable environment of one launch. Later `chdir`, workspace switches,
/// or resumed sessions observe the same values resolved at boot.
#[derive(Debug, Clone)]
pub struct LaunchEnvironmentSnapshot {
    layers: HashMap<LaunchEnvironmentSource, Layer>,
}

impl LaunchEnvironmentSnapshot {
    /// Resolve one name across every layer, most trusted first.
    pub fn get(&self, name: &str) -> Option<LaunchEnvironmentEntry> {
        self.get_from(name, &LaunchEnvironmentSource::ORDER)
    }

    /// Resolve one name only from `sources`, retaining canonical trust order.
    pub fn get_from(
        &self,
        name: &str,
        sources: &[LaunchEnvironmentSource],
    ) -> Option<LaunchEnvironmentEntry> {
        let key = lookup_key(name);
        for source in LaunchEnvironmentSource::ORDER {
            if !sources.contains(&source) {
                continue;
            }
            let Some(layer) = self.layers.get(&source) else {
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

/// Build the snapshot from each layer's contents. Inputs may be in any order;
/// lookup follows canonical trust order.
pub fn create_launch_environment_snapshot(
    layers: &[LaunchEnvironmentLayerInput],
) -> LaunchEnvironmentSnapshot {
    let mut copied = HashMap::new();
    for layer in layers {
        copied.insert(
            layer.source,
            Layer {
                path: layer.path.clone(),
                values: layer
                    .values
                    .iter()
                    .map(|(name, value)| (lookup_key(name), value.clone()))
                    .collect(),
            },
        );
    }
    LaunchEnvironmentSnapshot { layers: copied }
}

/// Context slot the launcher fills with this run's snapshot before config entries mount.
pub const DSH_LAUNCH_ENVIRONMENT_KEY: &str = "launchEnvironment";

/// Snapshot consisting only of the inherited process environment, used when a
/// host composition supplied no launcher-owned snapshot.
pub fn process_launch_environment_snapshot() -> LaunchEnvironmentSnapshot {
    create_launch_environment_snapshot(&[LaunchEnvironmentLayerInput {
        source: LaunchEnvironmentSource::Process,
        path: None,
        values: std::env::vars().collect(),
    }])
}

/// Detect SSH from non-empty `SSH_CONNECTION` or `SSH_TTY` inherited at launch.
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
        values: &[(&str, &str)],
    ) -> LaunchEnvironmentLayerInput {
        LaunchEnvironmentLayerInput {
            source,
            path: (source != LaunchEnvironmentSource::Process)
                .then(|| format!("/{}", source.as_str())),
            values: values
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[test]
    fn trust_order_and_layer_filtering_are_canonical() {
        let snapshot = create_launch_environment_snapshot(&[
            layer(
                LaunchEnvironmentSource::UserEnv,
                &[("A", "user"), ("U", "user")],
            ),
            layer(LaunchEnvironmentSource::Process, &[("A", "process")]),
            layer(
                LaunchEnvironmentSource::ProjectEnv,
                &[("A", "project"), ("P", "project")],
            ),
        ]);
        assert_eq!(snapshot.get("A").unwrap().value, "process");
        assert_eq!(
            snapshot.get("P").unwrap().source,
            LaunchEnvironmentSource::ProjectEnv
        );
        assert_eq!(
            snapshot
                .get_from(
                    "A",
                    &[
                        LaunchEnvironmentSource::UserEnv,
                        LaunchEnvironmentSource::ProjectEnv
                    ]
                )
                .unwrap()
                .value,
            "project"
        );
        assert_eq!(
            snapshot
                .get_from("A", &[LaunchEnvironmentSource::UserEnv])
                .unwrap()
                .value,
            "user"
        );
    }

    #[test]
    fn ssh_detection_uses_only_process_markers() {
        let project = create_launch_environment_snapshot(&[layer(
            LaunchEnvironmentSource::ProjectEnv,
            &[("SSH_CONNECTION", "project")],
        )]);
        assert!(!launched_through_ssh(&project));
        let process = create_launch_environment_snapshot(&[layer(
            LaunchEnvironmentSource::Process,
            &[("SSH_TTY", "/dev/ttys1")],
        )]);
        assert!(launched_through_ssh(&process));
    }
}


/// Compatibility spelling for the pre-union process snapshot helper.
pub use process_launch_environment_snapshot as process_environment_snapshot;
