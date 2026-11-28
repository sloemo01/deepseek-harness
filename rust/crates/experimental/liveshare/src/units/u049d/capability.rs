//! Owner-submitted plugin endpoint policies, read against the live platform catalog.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::types::{ShareCapabilityGroup, ViewerPluginPolicy, ViewerPluginPolicyMode};
use super::util::is_record;

pub type ShareablePluginCatalog = ShareCapabilityGroup;

/// Why one submission was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewerPluginPolicyRefusal {
    InvalidCapabilities,
    UnknownPlugin { plugin: String },
    EndpointNotOffered { plugin: String, endpoint: String },
}

impl ViewerPluginPolicyRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidCapabilities => "invalid-capabilities",
            Self::UnknownPlugin { .. } => "unknown-plugin",
            Self::EndpointNotOffered { .. } => "endpoint-not-offered",
        }
    }
}

/// The accepted policies, or the refusal that replaces them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewerPluginPolicySelection {
    Accepted {
        selection: Option<Vec<ViewerPluginPolicy>>,
    },
    Refused {
        refusal: ViewerPluginPolicyRefusal,
    },
}

fn endpoint_names(value: &Value) -> Option<Vec<String>> {
    let names = value.as_array()?;
    let mut result = Vec::with_capacity(names.len());
    for name in names {
        let name = name.as_str().filter(|name| !name.is_empty())?;
        result.push(name.to_owned());
    }
    Some(result)
}

/// Accept one submission against the endpoints the platform catalog offers.
///
/// Accepted output follows catalog order, deduplicates selected endpoints, sorts each
/// selected subset, drops `none` and empty selections, and stores no field at all when
/// nothing is exposed.
pub fn read_viewer_plugin_policies(
    offered: &[ShareablePluginCatalog],
    input: &Value,
) -> ViewerPluginPolicySelection {
    let Some(entries) = input.as_array() else {
        return ViewerPluginPolicySelection::Refused {
            refusal: ViewerPluginPolicyRefusal::InvalidCapabilities,
        };
    };
    let offered_by_plugin: BTreeMap<&str, &Vec<String>> = offered
        .iter()
        .map(|group| (group.plugin.as_str(), &group.endpoints))
        .collect();
    let mut accepted: BTreeMap<String, ViewerPluginPolicy> = BTreeMap::new();
    for entry in entries {
        if !is_record(entry) {
            return ViewerPluginPolicySelection::Refused {
                refusal: ViewerPluginPolicyRefusal::InvalidCapabilities,
            };
        }
        let Some(plugin) = entry
            .get("plugin")
            .and_then(Value::as_str)
            .filter(|plugin| !plugin.is_empty())
        else {
            return ViewerPluginPolicySelection::Refused {
                refusal: ViewerPluginPolicyRefusal::InvalidCapabilities,
            };
        };
        let Some(endpoints) = offered_by_plugin.get(plugin) else {
            return ViewerPluginPolicySelection::Refused {
                refusal: ViewerPluginPolicyRefusal::UnknownPlugin {
                    plugin: plugin.to_owned(),
                },
            };
        };
        let mode = match entry.get("mode").and_then(Value::as_str) {
            Some("all") => ViewerPluginPolicyMode::All,
            Some("none") => ViewerPluginPolicyMode::None,
            Some("selected") => ViewerPluginPolicyMode::Selected,
            _ => {
                return ViewerPluginPolicySelection::Refused {
                    refusal: ViewerPluginPolicyRefusal::InvalidCapabilities,
                };
            }
        };
        if mode == ViewerPluginPolicyMode::All {
            accepted.insert(
                plugin.to_owned(),
                ViewerPluginPolicy {
                    plugin: plugin.to_owned(),
                    mode,
                    endpoints: None,
                },
            );
            continue;
        }
        if mode == ViewerPluginPolicyMode::None {
            continue;
        }
        let Some(named) = entry.get("endpoints").and_then(endpoint_names) else {
            return ViewerPluginPolicySelection::Refused {
                refusal: ViewerPluginPolicyRefusal::InvalidCapabilities,
            };
        };
        let mut selected = BTreeSet::new();
        for endpoint in named {
            if !endpoints.iter().any(|candidate| candidate == &endpoint) {
                return ViewerPluginPolicySelection::Refused {
                    refusal: ViewerPluginPolicyRefusal::EndpointNotOffered {
                        plugin: plugin.to_owned(),
                        endpoint,
                    },
                };
            }
            selected.insert(endpoint);
        }
        if !selected.is_empty() {
            accepted.insert(
                plugin.to_owned(),
                ViewerPluginPolicy {
                    plugin: plugin.to_owned(),
                    mode,
                    endpoints: Some(selected.into_iter().collect()),
                },
            );
        }
    }
    let selection: Vec<ViewerPluginPolicy> = offered
        .iter()
        .filter_map(|group| accepted.get(&group.plugin).cloned())
        .collect();
    ViewerPluginPolicySelection::Accepted {
        selection: (!selection.is_empty()).then_some(selection),
    }
}

/// Intersect a share's endpoint policies with the methods currently offered.
pub fn exposed_endpoints(
    offered: &[ShareablePluginCatalog],
    access: super::types::ViewerPluginAccess,
    policies: &[ViewerPluginPolicy],
) -> Vec<String> {
    use super::types::ViewerPluginAccess;
    if access == ViewerPluginAccess::All {
        let mut exposed: Vec<String> = offered
            .iter()
            .flat_map(|group| group.endpoints.clone())
            .collect();
        exposed.sort();
        exposed.dedup();
        return exposed;
    }
    if access == ViewerPluginAccess::None {
        return Vec::new();
    }
    let offered_by_plugin: BTreeMap<&str, &Vec<String>> = offered
        .iter()
        .map(|group| (group.plugin.as_str(), &group.endpoints))
        .collect();
    let mut exposed = BTreeSet::new();
    for policy in policies {
        let Some(offered_endpoints) = offered_by_plugin.get(policy.plugin.as_str()) else {
            continue;
        };
        for endpoint in offered_endpoints.iter() {
            let named = policy.mode == ViewerPluginPolicyMode::All
                || policy
                    .endpoints
                    .as_ref()
                    .is_some_and(|selected| selected.contains(endpoint));
            if named {
                exposed.insert(endpoint.clone());
            }
        }
    }
    exposed.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog() -> Vec<ShareablePluginCatalog> {
        vec![ShareablePluginCatalog {
            plugin: "alpha".into(),
            package: None,
            titles: None,
            endpoints: vec!["alpha/a".into(), "alpha/b".into()],
            descriptions: None,
        }]
    }

    #[test]
    fn selected_policies_are_validated_deduplicated_sorted_and_catalog_ordered() {
        let input = json!([{"plugin":"alpha","mode":"selected","endpoints":["alpha/b","alpha/a","alpha/b"]}]);
        let ViewerPluginPolicySelection::Accepted {
            selection: Some(selection),
        } = read_viewer_plugin_policies(&catalog(), &input)
        else {
            panic!("submission must be accepted");
        };
        assert_eq!(
            selection[0].endpoints,
            Some(vec!["alpha/a".into(), "alpha/b".into()])
        );
    }

    #[test]
    fn withdrawn_offerings_expose_nothing_even_when_stored() {
        let policy = ViewerPluginPolicy {
            plugin: "alpha".into(),
            mode: ViewerPluginPolicyMode::All,
            endpoints: None,
        };
        assert!(
            exposed_endpoints(
                &[],
                super::super::types::ViewerPluginAccess::Custom,
                &[policy]
            )
            .is_empty()
        );
    }
}
