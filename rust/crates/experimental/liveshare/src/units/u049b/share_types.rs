//! Browser-safe share record readers and endpoint policy types.
//!
//! These readers deliberately accept only complete, well-typed records. A malformed
//! host answer means "not presentable", never a partially trusted permission.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::units::u049d::{ShareCapabilityGroup as OfferedPlugin, ViewerPluginPolicy};
use crate::units::u049d::{ViewerPluginAccess, ViewerPluginPolicyMode, ViewerSessionMode};

/// One owner-created share listed by the management UI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutgoingShare {
    pub share_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_ids: Option<Vec<String>>,
    pub session_title: String,
    pub link: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_mode: Option<ViewerSessionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allows_fork: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_plugins: Option<Vec<ViewerPluginPolicy>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_plugin_access: Option<ViewerPluginAccess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    pub online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<Value>,
}

/// One durable audit entry shown in owner share history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareAuditEntry {
    pub id: String,
    pub action: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
}

/// Confirmed ACL mode in the exact browser vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfirmedShareAccessMode {
    Open,
    Selected,
}

/// Browser-safe summary of the persisted ACL scope for one share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmedShareAccess {
    pub mode: ConfirmedShareAccessMode,
    pub selected_count: usize,
    pub deployment_count: usize,
}

/// Normalize one share access payload into a browser-safe summary.
pub fn read_access(value: &Value) -> Option<ConfirmedShareAccess> {
    let access = value.as_object()?;
    let mode = match access.get("mode").and_then(Value::as_str) {
        Some("open") => ConfirmedShareAccessMode::Open,
        Some("selected") => ConfirmedShareAccessMode::Selected,
        _ => return None,
    };
    Some(ConfirmedShareAccess {
        mode,
        selected_count: access.get("selected")?.as_array()?.len(),
        deployment_count: access.get("deploymentAllowedSubjectIds")?.as_array()?.len(),
    })
}

/// Read one endpoint list out of a decoded entry. Any non-string item invalidates the list.
fn read_endpoint_list(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()?
        .iter()
        .map(|endpoint| endpoint.as_str().map(str::to_owned))
        .collect()
}

/// Read one share's global plugin switch; unknown or absent values read as none.
pub fn read_plugin_access(value: &Value) -> ViewerPluginAccess {
    match value.as_str() {
        Some("all") => ViewerPluginAccess::All,
        Some("custom") => ViewerPluginAccess::Custom,
        _ => ViewerPluginAccess::None,
    }
}

fn read_titles(value: &Value) -> Option<BTreeMap<String, String>> {
    let object = value.as_object()?;
    Some(
        object
            .iter()
            .filter_map(|(language, title)| {
                title
                    .as_str()
                    .filter(|title| !title.is_empty())
                    .map(|title| (language.clone(), title.to_owned()))
            })
            .collect(),
    )
}

fn read_descriptions(value: &Value) -> Option<BTreeMap<String, String>> {
    let object = value.as_object()?;
    let descriptions: BTreeMap<String, String> = object
        .iter()
        .filter_map(|(endpoint, description)| {
            description
                .as_str()
                .filter(|description| !description.is_empty())
                .map(|description| (endpoint.clone(), description.to_owned()))
        })
        .collect();
    (!descriptions.is_empty()).then_some(descriptions)
}

/// Normalize the host-reported catalog into plugins this page can present, in host order.
pub fn read_offered_plugins(value: &Value) -> Vec<OfferedPlugin> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut offered = Vec::new();
    for entry in entries {
        let Some(group) = entry.as_object() else {
            continue;
        };
        let Some(plugin) = group
            .get("plugin")
            .and_then(Value::as_str)
            .filter(|plugin| !plugin.is_empty())
        else {
            continue;
        };
        let Some(endpoints) = group.get("endpoints").and_then(read_endpoint_list) else {
            continue;
        };
        let package = group
            .get("package")
            .and_then(Value::as_str)
            .filter(|package| !package.is_empty())
            .map(str::to_owned);
        let titles = group.get("titles").and_then(read_titles);
        let descriptions = group.get("descriptions").and_then(read_descriptions);
        offered.push(OfferedPlugin {
            plugin: plugin.to_owned(),
            package,
            titles,
            endpoints,
            descriptions,
        });
    }
    offered
}

/// Normalize one share's stored policies into entries this page can edit, in host order.
pub fn read_viewer_policies(value: &Value) -> Vec<ViewerPluginPolicy> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut policies = Vec::new();
    for entry in entries {
        let Some(policy) = entry.as_object() else {
            continue;
        };
        let Some(plugin) = policy
            .get("plugin")
            .and_then(Value::as_str)
            .filter(|plugin| !plugin.is_empty())
        else {
            continue;
        };
        let mode = match policy.get("mode").and_then(Value::as_str) {
            Some("all") => ViewerPluginPolicyMode::All,
            Some("none") => ViewerPluginPolicyMode::None,
            Some("selected") => ViewerPluginPolicyMode::Selected,
            _ => continue,
        };
        let endpoints = match policy.get("endpoints") {
            None => None,
            Some(raw) => {
                let Some(endpoints) = read_endpoint_list(raw) else {
                    continue;
                };
                Some(endpoints)
            }
        };
        policies.push(ViewerPluginPolicy {
            plugin: plugin.to_owned(),
            mode,
            endpoints,
        });
    }
    policies
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn access_summarizes_only_complete_records() {
        assert_eq!(
            read_access(&json!({
                "mode":"selected",
                "selected":[{"subjectId":"a"},{"subjectId":"b"}],
                "deploymentAllowedSubjectIds":["c"]
            })),
            Some(ConfirmedShareAccess {
                mode: ConfirmedShareAccessMode::Selected,
                selected_count: 2,
                deployment_count: 1,
            })
        );
        assert_eq!(
            read_access(&json!({"mode":"approval","selected":[],"deploymentAllowedSubjectIds":[]})),
            None
        );
        assert_eq!(
            read_access(&json!({"mode":"open","selected":[],"deploymentAllowedSubjectIds":"all"})),
            None
        );
    }

    #[test]
    fn offered_plugins_drop_unpresentable_entries_exactly() {
        let read = read_offered_plugins(&json!([
            {"endpoints":["session/list"]},
            {"plugin":"", "endpoints":[]},
            {"plugin":"no-endpoints"},
            {"plugin":"bad-entry", "endpoints":["session/list", 3]},
            {"plugin":"ui-chat", "package":"", "endpoints":[],
             "titles":{"zh":"聊天","en":""}, "descriptions":{"only":""}}
        ]));
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].plugin, "ui-chat");
        assert_eq!(read[0].package, None);
        assert_eq!(
            read[0]
                .titles
                .as_ref()
                .and_then(|t| t.get("zh"))
                .map(String::as_str),
            Some("聊天")
        );
        assert!(
            !read[0]
                .titles
                .as_ref()
                .is_some_and(|t| t.contains_key("en"))
        );
        assert_eq!(read[0].descriptions, None);
    }

    #[test]
    fn policies_require_valid_mode_and_endpoint_list() {
        assert_eq!(
            read_viewer_policies(&json!([
                {"plugin":"ui-chat","mode":"all"},
                {"plugin":"job","mode":"none"},
                {"plugin":"files","mode":"selected","endpoints":["files/read"]}
            ])),
            vec![
                ViewerPluginPolicy {
                    plugin: "ui-chat".into(),
                    mode: ViewerPluginPolicyMode::All,
                    endpoints: None
                },
                ViewerPluginPolicy {
                    plugin: "job".into(),
                    mode: ViewerPluginPolicyMode::None,
                    endpoints: None
                },
                ViewerPluginPolicy {
                    plugin: "files".into(),
                    mode: ViewerPluginPolicyMode::Selected,
                    endpoints: Some(vec!["files/read".into()])
                },
            ]
        );
        assert!(
            read_viewer_policies(&json!([
                {"plugin":"files","mode":"selected","endpoints":[3]},
                {"plugin":"job","mode":"sometimes"}
            ]))
            .is_empty()
        );
    }
}
