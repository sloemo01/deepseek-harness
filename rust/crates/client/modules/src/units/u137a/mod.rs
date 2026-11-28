//! Host graph validation and native client roster reconciliation.

use std::collections::{BTreeMap, BTreeSet};

use dsh_prelude::{
    serde::{self, Deserialize, Deserializer},
    serde_json::{self, Value},
};

type Config = BTreeMap<String, Value>;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "serde")]
pub struct Release {
    pub version: String,
    #[serde(default, deserialize_with = "present")]
    pub commit: Option<String>,
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    decoder: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(decoder).map(Some)
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "serde")]
pub struct Row {
    pub id: String,
    pub url: String,
    pub rev: String,
    #[serde(default)]
    pub inject: Vec<String>,
    #[serde(default)]
    pub external: Vec<String>,
    #[serde(default)]
    pub immediately: bool,
    #[serde(default, deserialize_with = "present")]
    pub config: Option<Config>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "serde", rename_all = "lowercase")]
pub enum Phase {
    Bootstrap,
    Application,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "serde")]
pub struct Batch {
    pub phase: Phase,
    pub url: String,
    pub rev: String,
    pub entries: Vec<String>,
}

#[derive(Deserialize)]
#[serde(crate = "serde")]
struct Wire {
    rev: String,
    #[serde(default, deserialize_with = "present")]
    release: Option<Release>,
    entries: Vec<Row>,
    batches: Vec<Batch>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Graph {
    pub rev: String,
    pub release: Option<Release>,
    entries: Vec<Row>,
    batches: Vec<Batch>,
    initial_batches: BTreeMap<String, usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvalidGraph {
    InvalidWire(String),
    DuplicateRow(String),
    DuplicateBatch(String),
    EmptyBatch(String),
    UnknownRow(String),
    OverlappingBatches(String),
    UnbatchedRow(String),
}

impl Graph {
    pub fn parse(wire: Value) -> Result<Self, InvalidGraph> {
        let Wire {
            rev,
            release,
            entries,
            batches,
        } = serde_json::from_value(wire)
            .map_err(|error| InvalidGraph::InvalidWire(error.to_string()))?;
        let mut ids = BTreeSet::new();
        for row in &entries {
            if !ids.insert(&row.id) {
                return Err(InvalidGraph::DuplicateRow(row.id.clone()));
            }
        }
        let mut urls = BTreeSet::new();
        let mut initial_batches = BTreeMap::new();
        for (index, batch) in batches.iter().enumerate() {
            if !urls.insert(&batch.url) {
                return Err(InvalidGraph::DuplicateBatch(batch.url.clone()));
            }
            if batch.entries.is_empty() {
                return Err(InvalidGraph::EmptyBatch(batch.url.clone()));
            }
            for id in &batch.entries {
                if !ids.contains(id) {
                    return Err(InvalidGraph::UnknownRow(id.clone()));
                }
                if initial_batches.insert(id.clone(), index).is_some() {
                    return Err(InvalidGraph::OverlappingBatches(id.clone()));
                }
            }
        }
        for id in ids {
            if !initial_batches.contains_key(id) {
                return Err(InvalidGraph::UnbatchedRow(id.clone()));
            }
        }
        Ok(Self {
            rev,
            release,
            entries,
            batches,
            initial_batches,
        })
    }

    pub fn entries(&self) -> &[Row] {
        &self.entries
    }

    pub fn initial_batch(&self, id: &str) -> Option<&Batch> {
        self.initial_batches
            .get(id)
            .map(|index| &self.batches[*index])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseChange {
    pub client: Option<Release>,
    pub previous: Option<Release>,
    pub host: Option<Release>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub revision: String,
    pub state: Activation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activation {
    Active,
    Waiting,
    Failed,
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action<'a> {
    Remove(&'a str),
    Install(&'a Row),
    Replace(&'a Row),
    Retry(&'a Row),
}

pub struct Roster {
    graph: Graph,
    boot: Option<Release>,
    host: Option<Release>,
    dismissed: Option<Option<Release>>,
    announcement: Option<ReleaseChange>,
}

impl Roster {
    pub fn new(graph: Graph) -> Self {
        Self {
            boot: graph.release.clone(),
            host: graph.release.clone(),
            graph,
            dismissed: None,
            announcement: None,
        }
    }

    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    pub fn release_change(&self) -> Option<&ReleaseChange> {
        self.announcement.as_ref()
    }

    pub fn dismiss_release(&mut self) {
        if self.announcement.take().is_some() {
            self.dismissed = Some(self.host.clone());
        }
    }

    pub fn sync(&mut self, wire: Value) -> Result<bool, InvalidGraph> {
        let release = wire
            .get("release")
            .and_then(|value| serde_json::from_value::<Release>(value.clone()).ok());
        let previous = std::mem::replace(&mut self.host, release);
        let matches = self.host == self.boot;
        if matches || self.dismissed.as_ref() == Some(&self.host) {
            self.announcement = None;
        } else if self
            .announcement
            .as_ref()
            .is_none_or(|change| change.host != self.host)
        {
            self.announcement = Some(ReleaseChange {
                client: self.boot.clone(),
                previous,
                host: self.host.clone(),
            });
        }
        if !matches {
            return Ok(false);
        }
        self.graph = Graph::parse(wire)?;
        Ok(true)
    }

    pub fn rebuilt(&mut self, id: &str, rev: String) -> bool {
        if self.host != self.boot {
            return false;
        }
        let Some(row) = self.graph.entries.iter_mut().find(|row| row.id == id) else {
            return false;
        };
        if row.rev == rev {
            return false;
        }
        row.rev = rev;
        true
    }

    pub fn reconcile<'a>(&'a self, installed: &'a BTreeMap<String, Installed>) -> Vec<Action<'a>> {
        if self.host != self.boot {
            return Vec::new();
        }
        let wanted: BTreeSet<_> = self
            .graph
            .entries
            .iter()
            .map(|row| row.id.as_str())
            .collect();
        let mut changes: Vec<_> = installed
            .keys()
            .filter(|id| !wanted.contains(id.as_str()))
            .map(|id| Action::Remove(id))
            .collect();
        for row in &self.graph.entries {
            let change = match installed.get(&row.id) {
                None => Action::Install(row),
                Some(existing)
                    if existing.revision != row.rev || existing.state == Activation::Missing =>
                {
                    Action::Replace(row)
                }
                Some(existing) if existing.state == Activation::Failed => Action::Retry(row),
                _ => continue,
            };
            changes.push(change);
        }
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn graph() -> Value {
        json!({
            "rev":"graph-1", "release":{"version":"0.1", "commit":"abc"},
            "entries":[
                {"id":"alpha","rev":"a","url":"/a","immediately":true},
                {"id":"beta","rev":"b","url":"/b","inject":["alpha"]}
            ],
            "batches":[{"phase":"bootstrap","url":"/ab","rev":"ab","entries":["alpha","beta"]}]
        })
    }

    #[test]
    fn every_row_belongs_to_exactly_one_initial_batch() {
        let mut wire = graph();
        assert_eq!(
            Graph::parse(wire.clone())
                .unwrap()
                .initial_batch("beta")
                .unwrap()
                .url,
            "/ab"
        );
        wire["batches"][0]["entries"] = json!(["alpha", "alpha"]);
        assert_eq!(
            Graph::parse(wire),
            Err(InvalidGraph::OverlappingBatches("alpha".into()))
        );
        let mut wire = graph();
        wire["batches"][0]["entries"] = json!(["alpha"]);
        assert_eq!(
            Graph::parse(wire),
            Err(InvalidGraph::UnbatchedRow("beta".into()))
        );
    }

    #[test]
    fn mismatched_releases_pause_graph_and_rebuilds_even_when_dismissed() {
        let mut roster = Roster::new(Graph::parse(graph()).unwrap());
        assert_eq!(roster.sync(json!({"release":{"version":"0.2"}})), Ok(false));
        assert_eq!(
            roster
                .release_change()
                .unwrap()
                .host
                .as_ref()
                .unwrap()
                .version,
            "0.2"
        );
        roster.dismiss_release();
        assert_eq!(roster.sync(json!({"release":{"version":"0.2"}})), Ok(false));
        assert!(roster.release_change().is_none());
        assert!(!roster.rebuilt("alpha", "new".into()));
        assert_eq!(roster.sync(graph()), Ok(true));
        assert!(roster.rebuilt("alpha", "new".into()));
        let installed = BTreeMap::from([
            (
                "alpha".into(),
                Installed {
                    revision: "a".into(),
                    state: Activation::Active,
                },
            ),
            (
                "removed".into(),
                Installed {
                    revision: "old".into(),
                    state: Activation::Active,
                },
            ),
        ]);
        let rows = roster.graph().entries();
        assert_eq!(
            roster.reconcile(&installed),
            [
                Action::Remove("removed"),
                Action::Replace(&rows[0]),
                Action::Install(&rows[1])
            ]
        );
    }
}
