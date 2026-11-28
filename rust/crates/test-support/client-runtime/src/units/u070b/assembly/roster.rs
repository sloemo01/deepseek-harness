//! Client roster and assembly-plan data machinery.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dsh_cordis::Context;
use serde_json::Value;

use super::super::fixtures::BoxFuture;

/// One browser plugin row as `dsh.client` declares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientRosterRow {
    pub name: String,
    pub inject: Vec<String>,
    pub immediately: bool,
}

pub const LOCAL_REV: &str = "local";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebBootEntry {
    pub id: String,
    pub url: String,
    pub rev: String,
    pub inject: Vec<String>,
    pub immediately: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebBootBatch {
    pub phase: String,
    pub url: String,
    pub rev: String,
    pub entries: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebBootGraph {
    pub rev: String,
    pub entries: Vec<WebBootEntry>,
    pub batches: Vec<WebBootBatch>,
}

/// Synthesize the raw boot graph for `rows`. Validation of duplicates and an
/// empty roster remains with the module-system parser during integration.
pub fn graph_from_roster(rows: &[ClientRosterRow]) -> WebBootGraph {
    let entries = rows
        .iter()
        .map(|row| WebBootEntry {
            id: row.name.clone(),
            url: format!("plugins/{}/client.js", row.name),
            rev: LOCAL_REV.to_string(),
            inject: row.inject.clone(),
            immediately: row.immediately,
        })
        .collect::<Vec<_>>();
    WebBootGraph {
        rev: LOCAL_REV.to_string(),
        batches: vec![WebBootBatch {
            phase: "application".to_string(),
            url: "plugins/local.js".to_string(),
            rev: LOCAL_REV.to_string(),
            entries: entries.iter().map(|entry| entry.id.clone()).collect(),
        }],
        entries,
    }
}

/// Immutable, name-addressable roster.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientRoster {
    rows: Vec<ClientRosterRow>,
}

impl ClientRoster {
    /// Build a roster from rows; duplicate names fail with the oracle message.
    pub fn of(rows: Vec<ClientRosterRow>) -> Result<Self, String> {
        let mut seen = HashSet::new();
        let mut duplicates = Vec::new();
        for row in &rows {
            if !seen.insert(row.name.clone()) && !duplicates.contains(&row.name) {
                duplicates.push(row.name.clone());
            }
        }
        if !duplicates.is_empty() {
            return Err(format!(
                "client-test-runtime: duplicate roster rows: {}",
                duplicates.join(", ")
            ));
        }
        Ok(Self { rows })
    }

    pub fn rows(&self) -> &[ClientRosterRow] {
        &self.rows
    }

    /// Keep only `names`, preserving roster order.
    pub fn pick(&self, names: &[&str]) -> Result<Self, String> {
        let keep = self.known(names, "pick")?;
        Ok(Self {
            rows: self
                .rows
                .iter()
                .filter(|row| keep.contains(row.name.as_str()))
                .cloned()
                .collect(),
        })
    }

    /// Keep the named rows plus every row they inject transitively, in roster order.
    pub fn closure(&self, names: &[&str], platform_seed: &HashSet<String>) -> Result<Self, String> {
        self.known(names, "closure")?;
        let by_name = self
            .rows
            .iter()
            .map(|row| (row.name.clone(), row.clone()))
            .collect::<HashMap<_, _>>();
        let mut keep = HashSet::new();
        fn visit(
            name: &str,
            from: Option<&str>,
            by_name: &HashMap<String, ClientRosterRow>,
            platform_seed: &HashSet<String>,
            keep: &mut HashSet<String>,
        ) -> Result<(), String> {
            if keep.contains(name) || platform_seed.contains(name) {
                return Ok(());
            }
            let Some(row) = by_name.get(name) else {
                return Err(format!(
                    "client-test-runtime: {} injects {name}, which is outside the roster",
                    from.unwrap_or("undefined")
                ));
            };
            keep.insert(name.to_string());
            for dependency in &row.inject {
                visit(dependency, Some(name), by_name, platform_seed, keep)?;
            }
            Ok(())
        }
        for name in names {
            visit(name, None, &by_name, platform_seed, &mut keep)?;
        }
        Ok(Self {
            rows: self
                .rows
                .iter()
                .filter(|row| keep.contains(row.name.as_str()))
                .cloned()
                .collect(),
        })
    }

    /// Drop `names`; unknown names fail with the roster listed.
    pub fn without(&self, names: &[&str]) -> Result<Self, String> {
        let drop = self.known(names, "without")?;
        Ok(Self {
            rows: self
                .rows
                .iter()
                .filter(|row| !drop.contains(row.name.as_str()))
                .cloned()
                .collect(),
        })
    }

    fn known<'a>(&self, names: &[&'a str], operation: &str) -> Result<HashSet<&'a str>, String> {
        let rostered = self
            .rows
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>();
        let unknown = names
            .iter()
            .copied()
            .filter(|name| !rostered.contains(name))
            .collect::<Vec<_>>();
        if !unknown.is_empty() {
            return Err(format!(
                "client-test-runtime: {operation}() names outside the roster: {}; roster: {}",
                unknown.join(", "),
                rostered.join(", ")
            ));
        }
        Ok(names.iter().copied().collect())
    }
}

/// Inject declaration accepted by client plugin modules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InjectSpec {
    None,
    List(Vec<String>),
    Named(Vec<String>),
}

impl InjectSpec {
    pub fn names(&self) -> Vec<String> {
        match self {
            Self::None => Vec::new(),
            Self::List(names) | Self::Named(names) => names.clone(),
        }
    }
}

pub type ApplyPlugin = Arc<
    dyn Fn(Context, Option<Value>) -> BoxFuture<'static, Result<(), String>>
        + Send
        + Sync
        + 'static,
>;

/// Module face materialized for one client plugin row.
#[derive(Clone)]
pub struct ClientPluginModule {
    pub inject: InjectSpec,
    pub apply: Option<ApplyPlugin>,
    pub config: Option<Value>,
}

impl ClientPluginModule {
    pub fn inert() -> Self {
        Self {
            inject: InjectSpec::None,
            apply: None,
            config: None,
        }
    }

    pub fn with_inject(names: Vec<String>) -> Self {
        Self {
            inject: InjectSpec::List(names),
            apply: None,
            config: None,
        }
    }
}

/// What to boot and what the test supplies itself.
#[derive(Clone)]
pub struct AssemblyPlan {
    pub roster: ClientRoster,
    pub provide: HashMap<String, ClientPluginModule>,
}

impl AssemblyPlan {
    pub fn new(roster: ClientRoster) -> Self {
        Self {
            roster,
            provide: HashMap::new(),
        }
    }
}

/// Validate a plan against its roster.
pub fn assert_plan(plan: &AssemblyPlan) -> Result<(), String> {
    let rostered = plan
        .roster
        .rows()
        .iter()
        .map(|row| row.name.as_str())
        .collect::<Vec<_>>();
    let unknown = plan
        .provide
        .keys()
        .filter(|name| !rostered.contains(&name.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        return Err(format!(
            "client-test-runtime: provide names rows outside the roster: {}; roster: {}",
            unknown.join(", "),
            rostered.join(", ")
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<ClientRosterRow> {
        vec![
            ClientRosterRow {
                name: "a".into(),
                inject: vec!["b".into()],
                immediately: false,
            },
            ClientRosterRow {
                name: "b".into(),
                inject: vec![],
                immediately: true,
            },
            ClientRosterRow {
                name: "c".into(),
                inject: vec![],
                immediately: false,
            },
        ]
    }

    #[test]
    fn roster_selection_and_errors_match_contract() {
        let roster = ClientRoster::of(rows()).unwrap();
        assert_eq!(roster.pick(&["a"]).unwrap().rows()[0].name, "a");
        assert!(
            roster
                .pick(&["ghost"])
                .unwrap_err()
                .contains("pick() names outside the roster")
        );
        let closure = roster.closure(&["a"], &HashSet::new()).unwrap();
        assert_eq!(
            closure
                .rows()
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(roster.without(&["b"]).unwrap().rows().len(), 2);
    }

    #[test]
    fn boot_graph_uses_local_revision_and_placeholders() {
        let graph = graph_from_roster(&rows());
        assert_eq!(graph.rev, "local");
        assert_eq!(graph.entries[0].url, "plugins/a/client.js");
        assert_eq!(graph.batches[0].entries, ["a", "b", "c"]);
        assert!(graph.entries[1].immediately);
    }
}
