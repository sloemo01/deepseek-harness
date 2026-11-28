//! Client-runtime session, workspace, fixture, translation, and snapshot doubles.

use std::collections::HashMap;

use dsh_prelude::serde_json::Value as JsonValue;

/// Minimal test-owned session row surfaced through the runtime adapter.
#[derive(Debug, Clone, PartialEq)]
pub struct ClientSessionFixture {
    pub id: String,
    pub title: String,
    pub workspace_id: String,
    pub archived: bool,
    pub events: Vec<JsonValue>,
}

/// Workspace row and stable ordering facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientWorkspaceFixture {
    pub id: String,
    pub name: String,
    pub cwd: String,
}

/// Runtime fixture state; IDs are explicit so snapshots do not depend on randomness.
#[derive(Debug, Default)]
pub struct ClientRuntimeFixtures {
    pub sessions: HashMap<String, ClientSessionFixture>,
    pub workspaces: HashMap<String, ClientWorkspaceFixture>,
}

impl ClientRuntimeFixtures {
    pub fn insert_session(&mut self, session: ClientSessionFixture) {
        self.sessions.insert(session.id.clone(), session);
    }
    pub fn insert_workspace(&mut self, workspace: ClientWorkspaceFixture) {
        self.workspaces.insert(workspace.id.clone(), workspace);
    }
    pub fn sessions_for_workspace(&self, workspace_id: &str) -> Vec<&ClientSessionFixture> {
        let mut rows: Vec<_> = self
            .sessions
            .values()
            .filter(|session| session.workspace_id == workspace_id)
            .collect();
        rows.sort_by(|left, right| left.id.cmp(&right.id));
        rows
    }
}

/// Dictionary interpolation: `{name}` placeholders resolve in argument order by key.
pub fn translate_fixture(template: &str, arguments: &HashMap<&str, &str>) -> String {
    let mut output = template.to_string();
    for (key, value) in arguments {
        output = output.replace(&format!("{{{key}}}"), value);
    }
    output
}

/// Deterministic normalized client snapshot: JSON object keys sorted recursively.
pub fn snapshot_json(value: &JsonValue) -> String {
    match value {
        JsonValue::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            format!(
                "{{{}}}",
                keys.into_iter()
                    .map(|key| format!(
                        "{}:{}",
                        dsh_prelude::serde_json::to_string(key).unwrap(),
                        snapshot_json(&map[key])
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
        JsonValue::Array(values) => format!(
            "[{}]",
            values
                .iter()
                .map(snapshot_json)
                .collect::<Vec<_>>()
                .join(",")
        ),
        other => dsh_prelude::serde_json::to_string(other).unwrap(),
    }
}

/// Context-menu item shape asserted by client feature tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenuItem {
    pub id: String,
    pub label: String,
    pub enabled: bool,
    pub destructive: bool,
}

/// Config form field shape shared with runtime-mounted declaration tests.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigFormField {
    pub key: String,
    pub title: String,
    pub value: JsonValue,
    pub sensitive: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    #[test]
    fn sessions_are_stable_sorted() {
        let mut fixtures = ClientRuntimeFixtures::default();
        for id in ["b", "a"] {
            fixtures.insert_session(ClientSessionFixture {
                id: id.into(),
                title: id.into(),
                workspace_id: "w".into(),
                archived: false,
                events: vec![],
            });
        }
        let rows = fixtures.sessions_for_workspace("w");
        assert_eq!(rows[0].id, "a");
    }
    #[test]
    fn snapshot_json_is_canonical() {
        assert_eq!(
            snapshot_json(&json!({"b":[2,1],"a":{"d":4,"c":3}})),
            "{\"a\":{\"c\":3,\"d\":4},\"b\":[2,1]}"
        );
    }
}
