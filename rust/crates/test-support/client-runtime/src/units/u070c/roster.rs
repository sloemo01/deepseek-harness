//! Ordered whole-client rosters, boot-graph synthesis, and assembly-plan validation.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value as JsonValue;

use super::context::TestContext;

pub const LOCAL_REV: &str = "local";

/// Module names the shell seeds before any row loads; an inject edge to one of
/// them is satisfied without a roster row.
pub const PLATFORM_MODULES: &[&str] = &[
    "react",
    "react/jsx-runtime",
    "react-dom",
    "react-dom/client",
    "@deepseek-ai/cordis",
    "zod",
    "@tanstack/react-virtual",
    "@deepseek-ai/dsh-client-store",
    "@deepseek-ai/dsh-client-ui-slots",
    "@deepseek-ai/dsh-client-ui-primitives",
    "@deepseek-ai/dsh-client-ui-dockkit",
];

/// One browser plugin row as `dsh.client` declares it, keyed by package name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ClientRosterRow {
    /// Package name (== manifest entry id == Loader entry name).
    pub name: String,
    /// Package-name dependency edges from `dsh.client.inject` (`[]` when absent).
    #[serde(default)]
    pub inject: Vec<String>,
    /// Stage-one prefetch mark from `dsh.client.immediately` (`false` when absent).
    #[serde(default)]
    pub immediately: bool,
}

impl ClientRosterRow {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            inject: Vec::new(),
            immediately: false,
        }
    }
}

/// One composed client entry on the web boot wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WebBootEntry {
    pub id: String,
    pub url: String,
    pub rev: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inject: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub immediately: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Initial scheduling phase for one revisioned combo script.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum WebBootBatchPhase {
    Bootstrap,
    Application,
}

/// One initial combo script descriptor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WebBootBatch {
    pub phase: WebBootBatchPhase,
    pub url: String,
    pub rev: String,
    pub entries: Vec<String>,
}

/// Raw boot graph as `createClientModuleSystem` consumes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WebBootGraph {
    pub rev: String,
    pub entries: Vec<WebBootEntry>,
    pub batches: Vec<WebBootBatch>,
}

/// Synthesize the raw `WebBootGraph` for `rows`: one `application` batch,
/// `rev: "local"`, and placeholder per-row client references. Validation of
/// duplicates and empty graphs remains in the module-system parser.
pub fn graph_from_roster(rows: &[ClientRosterRow]) -> WebBootGraph {
    let entries: Vec<WebBootEntry> = rows
        .iter()
        .map(|row| WebBootEntry {
            id: row.name.clone(),
            url: format!("plugins/{}/client.js", row.name),
            rev: LOCAL_REV.to_owned(),
            inject: row.inject.clone(),
            immediately: row.immediately,
        })
        .collect();
    WebBootGraph {
        rev: LOCAL_REV.to_owned(),
        batches: vec![WebBootBatch {
            phase: WebBootBatchPhase::Application,
            url: "plugins/local.js".to_owned(),
            rev: LOCAL_REV.to_owned(),
            entries: entries.iter().map(|entry| entry.id.clone()).collect(),
        }],
        entries,
    }
}

/// Immutable, name-addressable roster.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientRoster {
    rows: Arc<Vec<ClientRosterRow>>,
}

impl ClientRoster {
    /// Build a roster from rows; duplicate names are rejected and listed once,
    /// in first-duplicated order.
    pub fn of(rows: impl Into<Vec<ClientRosterRow>>) -> Result<Self, String> {
        let rows = rows.into();
        let mut seen = HashSet::new();
        let mut duplicates = Vec::<String>::new();
        for row in &rows {
            if !seen.insert(row.name.clone()) && !duplicates.iter().any(|name| *name == row.name) {
                duplicates.push(row.name.clone());
            }
        }
        if !duplicates.is_empty() {
            return Err(format!(
                "client-test-runtime: duplicate roster rows: {}",
                duplicates.join(", ")
            ));
        }
        Ok(Self {
            rows: Arc::new(rows),
        })
    }

    /// Construct without validation; internal composition passes already
    /// performed duplicate checks while deriving the rows.
    fn trusted(rows: Vec<ClientRosterRow>) -> Self {
        Self {
            rows: Arc::new(rows),
        }
    }

    pub fn rows(&self) -> &[ClientRosterRow] {
        &self.rows
    }

    /// Keep only `names`, preserving roster order.
    pub fn pick(&self, names: &[impl AsRef<str>]) -> Result<Self, String> {
        let keep = self.known(names, "pick")?;
        Ok(Self::trusted(
            self.rows
                .iter()
                .filter(|row| keep.contains(&row.name))
                .cloned()
                .collect(),
        ))
    }

    /// Keep the named rows and every row they inject, transitively, in roster
    /// order. Platform seed modules end the walk.
    pub fn closure(&self, names: &[impl AsRef<str>]) -> Result<Self, String> {
        self.known(names, "closure")?;
        let by_name: HashMap<&str, &ClientRosterRow> = self
            .rows
            .iter()
            .map(|row| (row.name.as_str(), row))
            .collect();
        let platform: HashSet<&str> = PLATFORM_MODULES.iter().copied().collect();
        let mut keep = HashSet::<String>::new();

        fn visit(
            name: &str,
            from: Option<&str>,
            by_name: &HashMap<&str, &ClientRosterRow>,
            platform: &HashSet<&str>,
            keep: &mut HashSet<String>,
        ) -> Result<(), String> {
            if keep.contains(name) || platform.contains(name) {
                return Ok(());
            }
            let Some(row) = by_name.get(name) else {
                return Err(format!(
                    "client-test-runtime: {} injects {}, which is outside the roster",
                    from.unwrap_or("undefined"),
                    name
                ));
            };
            keep.insert(name.to_owned());
            for dependency in &row.inject {
                visit(dependency, Some(name), by_name, platform, keep)?;
            }
            Ok(())
        }

        for name in names {
            visit(name.as_ref(), None, &by_name, &platform, &mut keep)?;
        }
        Ok(Self::trusted(
            self.rows
                .iter()
                .filter(|row| keep.contains(&row.name))
                .cloned()
                .collect(),
        ))
    }

    /// Drop `names`, preserving the order of the rows that remain.
    pub fn without(&self, names: &[impl AsRef<str>]) -> Result<Self, String> {
        let drop = self.known(names, "without")?;
        Ok(Self::trusted(
            self.rows
                .iter()
                .filter(|row| !drop.contains(&row.name))
                .cloned()
                .collect(),
        ))
    }

    fn known(&self, names: &[impl AsRef<str>], operation: &str) -> Result<HashSet<String>, String> {
        let rostered: Vec<&str> = self.rows.iter().map(|row| row.name.as_str()).collect();
        let unknown: Vec<&str> = names
            .iter()
            .map(AsRef::as_ref)
            .filter(|name| !rostered.contains(name))
            .collect();
        if !unknown.is_empty() {
            return Err(format!(
                "client-test-runtime: {operation}() names outside the roster: {}; roster: {}",
                unknown.join(", "),
                rostered.join(", ")
            ));
        }
        Ok(names.iter().map(|name| name.as_ref().to_owned()).collect())
    }
}

/// One object-form inject entry. Cordis object values carry requirement
/// metadata; this native representation preserves the part that changes
/// activation readiness instead of collapsing every entry to a bare key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InjectRequirement {
    pub name: String,
    pub required: bool,
}

impl InjectRequirement {
    pub fn required(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            required: true,
        }
    }

    pub fn optional(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            required: false,
        }
    }
}

/// Both shapes of a browser plugin module's Cordis inject declaration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PluginInject {
    #[default]
    None,
    /// Array form: every named service is required.
    List(Vec<String>),
    /// Object form: each key is present with its requirement semantics.
    Map(Vec<InjectRequirement>),
}

impl PluginInject {
    /// Every service key in declaration order, independent of requirement.
    pub fn names(&self) -> Vec<String> {
        match self {
            Self::None => Vec::new(),
            Self::List(names) => names.clone(),
            Self::Map(names) => names.iter().map(|entry| entry.name.clone()).collect(),
        }
    }

    /// Required service keys in declaration order. Array-form entries are all required.
    pub fn required_names(&self) -> Vec<String> {
        match self {
            Self::None => Vec::new(),
            Self::List(names) => names.clone(),
            Self::Map(names) => names
                .iter()
                .filter(|entry| entry.required)
                .map(|entry| entry.name.clone())
                .collect(),
        }
    }
}

/// Native module face materialized for one client plugin row.
///
/// TypeScript imports a dynamic namespace object. Rust plugin modules are
/// statically linked trait objects; `apply` remains the one lifecycle seat and
/// receives the same opaque JSON config value the Loader would pass.
#[async_trait]
pub trait ClientPluginModule: Send + Sync {
    fn inject(&self) -> PluginInject {
        PluginInject::None
    }

    fn config_schema(&self) -> Option<&JsonValue> {
        None
    }

    async fn apply(&self, ctx: &TestContext, config: Option<JsonValue>) -> Result<(), String>;
}

/// A trivial plugin module useful for composition tests.
pub struct FunctionPlugin<F>
where
    F: Fn(&TestContext, Option<JsonValue>) -> Result<(), String> + Send + Sync,
{
    pub inject: PluginInject,
    pub apply: F,
}

#[async_trait]
impl<F> ClientPluginModule for FunctionPlugin<F>
where
    F: Fn(&TestContext, Option<JsonValue>) -> Result<(), String> + Send + Sync,
{
    fn inject(&self) -> PluginInject {
        self.inject.clone()
    }

    async fn apply(&self, ctx: &TestContext, config: Option<JsonValue>) -> Result<(), String> {
        (self.apply)(ctx, config)
    }
}

/// What to boot and what the test supplies itself.
#[derive(Clone)]
pub struct AssemblyPlan {
    pub roster: ClientRoster,
    /// Row replacements by package name (the test's own implementation of that row).
    pub provide: BTreeMap<String, Arc<dyn ClientPluginModule>>,
}

impl AssemblyPlan {
    pub fn new(roster: ClientRoster) -> Self {
        Self {
            roster,
            provide: BTreeMap::new(),
        }
    }

    pub fn provide(mut self, name: impl Into<String>, module: Arc<dyn ClientPluginModule>) -> Self {
        self.provide.insert(name.into(), module);
        self
    }
}

/// Validate a plan against its roster.
pub fn assert_plan(plan: &AssemblyPlan) -> Result<(), String> {
    let rostered: Vec<&str> = plan
        .roster
        .rows()
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    let unknown: Vec<&str> = plan
        .provide
        .keys()
        .map(String::as_str)
        .filter(|name| !rostered.contains(name))
        .collect();
    if unknown.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "client-test-runtime: provide names rows outside the roster: {}; roster: {}",
            unknown.join(", "),
            rostered.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, inject: &[&str], immediately: bool) -> ClientRosterRow {
        ClientRosterRow {
            name: name.to_owned(),
            inject: inject.iter().map(|value| (*value).to_owned()).collect(),
            immediately,
        }
    }

    #[test]
    fn graph_matches_oracle_shape() {
        let rows = vec![
            row("@deepseek-ai/dsh-client-modules", &[], true),
            row("@x/b", &["@x/a"], true),
        ];
        let graph = graph_from_roster(&rows);
        assert_eq!(graph.rev, "local");
        assert_eq!(graph.entries[1].url, "plugins/@x/b/client.js");
        assert_eq!(graph.entries[1].inject, ["@x/a"]);
        assert_eq!(graph.batches[0].entries.len(), 2);
    }

    #[test]
    fn roster_operations_preserve_order_and_fail_loud() {
        let roster = ClientRoster::of(vec![
            row("a", &[], true),
            row("d", &[], false),
            row("b", &["a"], false),
            row("c", &["b"], false),
        ])
        .unwrap();
        assert_eq!(
            roster
                .closure(&["c"])
                .unwrap()
                .rows()
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert_eq!(
            roster
                .pick(&["c", "a"])
                .unwrap()
                .rows()
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert!(
            roster
                .without(&["zz"])
                .unwrap_err()
                .contains("without() names outside the roster: zz")
        );
        assert!(
            ClientRoster::of(vec![row("a", &[], false), row("a", &[], false)])
                .unwrap_err()
                .contains("duplicate roster rows: a")
        );
    }
}
