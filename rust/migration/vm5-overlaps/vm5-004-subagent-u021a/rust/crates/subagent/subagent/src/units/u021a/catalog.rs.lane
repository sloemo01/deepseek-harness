//! Parent-owned durable subagent catalog events and their chunked projection.

use std::collections::HashSet;
use std::sync::Arc;

use dsh_core::events::EventEnvelope;
use dsh_core::ids::{SessionId, SessionLogOffset};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value, json};
use dsh_util_chunked_list::units::u074c::{ChunkedList, append_chunked_list, iterate_chunked_list};

use crate::units::u021a::names::is_agent_name;
use crate::units::u021a::projection_types::SubagentCatalogEntry;

/// Catalog payload version emitted by local and external child creation.
pub const SUBAGENT_CATALOG_VERSION: u8 = 3;

/// Parent catalog versions: v0 local modes, v1 unknown children, v2 external
/// executions, v3 sibling-unique names.
#[derive(Debug, Clone, PartialEq)]
pub enum SubagentCatalogEvent {
    OneShot {
        version: u8,
        child_id: SessionId,
        child_created_at: u64,
        label: Option<String>,
    },
    Continuable {
        version: u8,
        child_id: SessionId,
        child_created_at: u64,
        label: String,
        name: Option<String>,
    },
    Unknown {
        child_id: SessionId,
        child_created_at: u64,
        label: Option<String>,
    },
    External {
        version: u8,
        child_id: SessionId,
        child_created_at: u64,
        label: Option<String>,
        name: Option<String>,
    },
}

impl Default for SubagentCatalogEvent {
    fn default() -> Self {
        Self::Unknown {
            child_id: SessionId::from(""),
            child_created_at: 0,
            label: None,
        }
    }
}

impl SubagentCatalogEvent {
    pub fn child_id(&self) -> &SessionId {
        match self {
            Self::OneShot { child_id, .. }
            | Self::Continuable { child_id, .. }
            | Self::Unknown { child_id, .. }
            | Self::External { child_id, .. } => child_id,
        }
    }

    pub fn child_created_at(&self) -> u64 {
        match self {
            Self::OneShot {
                child_created_at, ..
            }
            | Self::Continuable {
                child_created_at, ..
            }
            | Self::Unknown {
                child_created_at, ..
            }
            | Self::External {
                child_created_at, ..
            } => *child_created_at,
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::OneShot {
                version,
                child_id,
                child_created_at,
                label,
            } => {
                let mut value = json!({
                    "version": version,
                    "childId": child_id,
                    "childCreatedAt": child_created_at,
                    "mode": "one-shot",
                });
                if let Some(label) = label {
                    value["label"] = json!(label);
                }
                value
            }
            Self::Continuable {
                version,
                child_id,
                child_created_at,
                label,
                name,
            } => {
                let mut value = json!({
                    "version": version,
                    "childId": child_id,
                    "childCreatedAt": child_created_at,
                    "mode": "continuable",
                    "label": label,
                });
                if let Some(name) = name {
                    value["name"] = json!(name);
                }
                value
            }
            Self::Unknown {
                child_id,
                child_created_at,
                label,
            } => {
                let mut value = json!({
                    "version": 1,
                    "childId": child_id,
                    "childCreatedAt": child_created_at,
                    "mode": "unknown",
                });
                if let Some(label) = label {
                    value["label"] = json!(label);
                }
                value
            }
            Self::External {
                version,
                child_id,
                child_created_at,
                label,
                name,
            } => {
                let mut value = json!({
                    "version": version,
                    "childId": child_id,
                    "childCreatedAt": child_created_at,
                    "mode": "external",
                });
                if let Some(label) = label {
                    value["label"] = json!(label);
                }
                if let Some(name) = name {
                    value["name"] = json!(name);
                }
                value
            }
        }
    }

    /// Strictly parse one persisted catalog event payload.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let object = value
            .as_object()
            .ok_or_else(|| "subagent catalog payload must be an object".to_owned())?;
        let allowed = [
            "version",
            "childId",
            "childCreatedAt",
            "mode",
            "label",
            "name",
        ];
        for key in object.keys() {
            if !allowed.contains(&key.as_str()) {
                return Err(format!(
                    "subagent catalog payload has unknown field \"{key}\""
                ));
            }
        }
        let version = object
            .get("version")
            .and_then(Value::as_u64)
            .ok_or_else(|| "subagent catalog version must be an integer".to_owned())?;
        let version = u8::try_from(version)
            .map_err(|_| "subagent catalog version must be an integer".to_owned())?;
        let child_id = object
            .get("childId")
            .and_then(Value::as_str)
            .ok_or_else(|| "subagent catalog childId must be a string".to_owned())?;
        let child_created_at = object
            .get("childCreatedAt")
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                "subagent catalog childCreatedAt must be a non-negative integer".to_owned()
            })?;
        let mode = object
            .get("mode")
            .and_then(Value::as_str)
            .ok_or_else(|| "subagent catalog mode must be a string".to_owned())?;
        let label = match object.get("label") {
            None => None,
            Some(Value::String(label)) => Some(label.clone()),
            _ => return Err("subagent catalog label must be a string".to_owned()),
        };
        let name = match object.get("name") {
            None => None,
            Some(Value::String(name)) if is_agent_name(name) => Some(name.clone()),
            Some(Value::String(_)) => {
                return Err("subagent catalog name is an invalid agent name".to_owned());
            }
            _ => return Err("subagent catalog name must be a string".to_owned()),
        };
        match (version, mode) {
            (0 | 1, "one-shot") => {
                if name.is_some() {
                    return Err("subagent catalog one-shot v0/v1 cannot carry name".to_owned());
                }
                Ok(Self::OneShot {
                    version,
                    child_id: SessionId::from(child_id),
                    child_created_at,
                    label,
                })
            }
            (0 | 1, "continuable") => {
                if name.is_some() {
                    return Err("subagent catalog continuable v0/v1 cannot carry name".to_owned());
                }
                Ok(Self::Continuable {
                    version,
                    child_id: SessionId::from(child_id),
                    child_created_at,
                    label: label.ok_or_else(|| {
                        "subagent catalog continuable label is required".to_owned()
                    })?,
                    name: None,
                })
            }
            (1, "unknown") => {
                if name.is_some() {
                    return Err("subagent catalog unknown v1 cannot carry name".to_owned());
                }
                Ok(Self::Unknown {
                    child_id: SessionId::from(child_id),
                    child_created_at,
                    label,
                })
            }
            (2, "external") => {
                if name.is_some() {
                    return Err("subagent catalog external v2 cannot carry name".to_owned());
                }
                Ok(Self::External {
                    version,
                    child_id: SessionId::from(child_id),
                    child_created_at,
                    label,
                    name: None,
                })
            }
            (3, "continuable") => Ok(Self::Continuable {
                version,
                child_id: SessionId::from(child_id),
                child_created_at,
                label: label
                    .ok_or_else(|| "subagent catalog continuable label is required".to_owned())?,
                name: Some(name.ok_or_else(|| "subagent catalog v3 name is required".to_owned())?),
            }),
            (3, "external") => Ok(Self::External {
                version,
                child_id: SessionId::from(child_id),
                child_created_at,
                label,
                name: Some(name.ok_or_else(|| "subagent catalog v3 name is required".to_owned())?),
            }),
            _ => Err("subagent catalog version/mode combination is unsupported".to_owned()),
        }
    }

    /// Project to the client row by dropping version and renaming identity fields.
    pub fn to_entry(&self) -> SubagentCatalogEntry {
        match self {
            Self::OneShot {
                child_id,
                child_created_at,
                label,
                ..
            } => SubagentCatalogEntry::OneShot {
                id: child_id.clone(),
                created_at: *child_created_at,
                label: label.clone(),
            },
            Self::Continuable {
                child_id,
                child_created_at,
                label,
                name,
                ..
            } => SubagentCatalogEntry::Continuable {
                id: child_id.clone(),
                created_at: *child_created_at,
                label: label.clone(),
                name: name.clone(),
            },
            Self::Unknown {
                child_id,
                child_created_at,
                label,
            } => SubagentCatalogEntry::Unknown {
                id: child_id.clone(),
                created_at: *child_created_at,
                label: label.clone(),
            },
            Self::External {
                child_id,
                child_created_at,
                label,
                name,
                ..
            } => SubagentCatalogEntry::External {
                id: child_id.clone(),
                created_at: *child_created_at,
                label: label.clone(),
                name: name.clone(),
            },
        }
    }
}

impl Serialize for SubagentCatalogEvent {
    fn serialize<S: dsh_prelude::serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SubagentCatalogEvent {
    fn deserialize<D: dsh_prelude::serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_json(&value).map_err(dsh_prelude::serde::de::Error::custom)
    }
}

/// Host fold state for one parent catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    crate = "dsh_prelude::serde",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub struct SubagentCatalogState {
    pub inherited_event_count: SessionLogOffset,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<Arc<ChunkedList<SubagentCatalogEvent>>>,
}

impl SubagentCatalogState {
    pub fn new(inherited_event_count: SessionLogOffset) -> Self {
        Self {
            inherited_event_count,
            head: None,
        }
    }

    /// Fold one Session event. Facts inherited across a fork boundary are excluded.
    pub fn apply(&self, event: &EventEnvelope) -> Result<Self, String> {
        if event.kind != "subagent/catalog" || event.seq.get() < self.inherited_event_count.get() {
            return Ok(self.clone());
        }
        let data = SubagentCatalogEvent::from_json(&event.data)?;
        Ok(Self {
            inherited_event_count: self.inherited_event_count,
            head: Some(append_chunked_list(self.head.as_ref(), data)),
        })
    }

    /// Materialize complete and unknown-mode child identities in parent catalog event order.
    pub fn entries(&self) -> Vec<SubagentCatalogEntry> {
        iterate_chunked_list(self.head.as_ref())
            .map(SubagentCatalogEvent::to_entry)
            .collect()
    }
}

/// Build the current-version direct-child discovery fact for a session-backed child.
pub fn catalog_child_event(
    child_id: SessionId,
    child_created_at: u64,
    label: String,
    name: String,
) -> SubagentCatalogEvent {
    SubagentCatalogEvent::Continuable {
        version: SUBAGENT_CATALOG_VERSION,
        child_id,
        child_created_at,
        label,
        name: Some(name),
    }
}

/// Build the current-version fact for an external execution without a local child Session.
pub fn external_catalog_child_event(
    child_id: SessionId,
    child_created_at: u64,
    label: String,
    name: String,
) -> SubagentCatalogEvent {
    SubagentCatalogEvent::External {
        version: SUBAGENT_CATALOG_VERSION,
        child_id,
        child_created_at,
        label: Some(label),
        name: Some(name),
    }
}

/// Backward-compatible value shape appended by `establishCatalogChild` in TypeScript.
pub fn establish_catalog_child_data(
    child_id: SessionId,
    child_created_at: u64,
    label: String,
    name: String,
) -> Value {
    catalog_child_event(child_id, child_created_at, label, name).to_json()
}

/// Backward-compatible value shape appended by `establishExternalCatalogChild` in TypeScript.
pub fn establish_external_catalog_child_data(
    child_id: SessionId,
    child_created_at: u64,
    label: String,
    name: String,
) -> Value {
    external_catalog_child_event(child_id, child_created_at, label, name).to_json()
}

/// Collect the names recorded in one parent's catalog.
pub fn catalog_names(entries: &[SubagentCatalogEntry]) -> HashSet<String> {
    entries
        .iter()
        .filter_map(|entry| entry.name().map(ToOwned::to_owned))
        .collect()
}

/// Validate a checkpoint object enough to reject malformed owned state early.
pub fn validate_catalog_state_json(value: &Value) -> Result<(), String> {
    let Some(object) = value.as_object() else {
        return Err("subagent catalog state must be an object".to_owned());
    };
    let mut keys = Map::new();
    keys.insert("inheritedEventCount".to_owned(), Value::Null);
    keys.insert("head".to_owned(), Value::Null);
    for key in object.keys() {
        if !keys.contains_key(key) {
            return Err(format!(
                "subagent catalog state has unknown field \"{key}\""
            ));
        }
    }
    if !object.contains_key("inheritedEventCount") {
        return Err("subagent catalog state requires inheritedEventCount".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionSeq;

    #[test]
    fn projects_events_in_order_and_excludes_inherited() {
        let mut state = SubagentCatalogState::new(SessionLogOffset::try_from(1).unwrap());
        for (seq, name) in [(0, "ignored"), (1, "child-a")] {
            state = state
                .apply(&EventEnvelope {
                    kind: "subagent/catalog".to_owned(),
                    seq: SessionSeq::try_from(seq).unwrap(),
                    time: seq as i64,
                    data: establish_catalog_child_data(
                        SessionId::from(format!("s{seq}")),
                        100,
                        "label".to_owned(),
                        name.to_owned(),
                    ),
                    ignorable: None,
                    surface_op: None,
                    source_event_seqs: None,
                })
                .unwrap();
        }
        let entries = state.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name(), Some("child-a"));
    }
}
