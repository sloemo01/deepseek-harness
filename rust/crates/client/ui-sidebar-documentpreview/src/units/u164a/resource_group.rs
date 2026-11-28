//! Resource-membership change grouping used by document reload orchestration.

use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ResourceSnapshot {
    Live { version: String },
    Failed { code: String },
    Missing,
}

impl ResourceSnapshot {
    fn key(&self) -> Option<String> {
        match self {
            Self::Live { version } => Some(format!("live:{version}")),
            Self::Failed { code } => Some(format!("failed:{code}")),
            Self::Missing => None,
        }
    }
}

/// Tracks a set of resource ids. The initial baseline never emits `changed`;
/// only an actual membership/version/failure key transition does.
#[derive(Default)]
pub struct ResourceGroup {
    members: HashMap<String, String>,
    open: HashSet<String>,
    baseline_done: bool,
}

pub enum GroupObservation {
    Changed,
    Unchanged,
    ClosedEmpty,
}

impl ResourceGroup {
    pub fn observe<I>(&mut self, snapshots: I) -> GroupObservation
    where
        I: IntoIterator<Item = (String, ResourceSnapshot)>,
    {
        let next: HashMap<String, String> = snapshots
            .into_iter()
            .filter_map(|(id, snapshot)| snapshot.key().map(|key| (id, key)))
            .collect();
        if !self.baseline_done {
            self.members = next;
            self.open = self.members.keys().cloned().collect();
            self.baseline_done = true;
            return GroupObservation::Unchanged;
        }
        if next == self.members {
            return GroupObservation::Unchanged;
        }
        let transitioned = next
            .iter()
            .any(|(id, key)| self.members.get(id) != Some(key))
            || self.members.keys().any(|id| !next.contains_key(id));
        self.open.retain(|id| next.contains_key(id));
        self.open.extend(next.keys().cloned());
        self.members = next;
        if transitioned {
            GroupObservation::Changed
        } else if self.open.is_empty() {
            GroupObservation::ClosedEmpty
        } else {
            GroupObservation::Unchanged
        }
    }

    pub fn close(&mut self, id: &str) {
        self.open.remove(id);
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baseline_is_silent_and_version_transition_is_reported_once() {
        let mut group = ResourceGroup::default();
        let live = |version: &str| {
            vec![(
                "a".to_owned(),
                ResourceSnapshot::Live {
                    version: version.into(),
                },
            )]
        };
        assert!(matches!(
            group.observe(live("1")),
            GroupObservation::Unchanged
        ));
        assert!(matches!(
            group.observe(live("1")),
            GroupObservation::Unchanged
        ));
        assert!(matches!(
            group.observe(live("2")),
            GroupObservation::Changed
        ));
        assert!(matches!(
            group.observe(live("2")),
            GroupObservation::Unchanged
        ));
    }

    #[test]
    fn failure_key_is_distinct_from_live_key() {
        let mut group = ResourceGroup::default();
        assert!(matches!(
            group.observe(vec![(
                "a".into(),
                ResourceSnapshot::Failed { code: "x".into() }
            )]),
            GroupObservation::Unchanged
        ));
        assert!(matches!(
            group.observe(vec![(
                "a".into(),
                ResourceSnapshot::Live {
                    version: "1".into()
                }
            )]),
            GroupObservation::Changed
        ));
    }
}
