//! Per-session schedule activity, ported from `session-schedule-state.ts`:
//! the sidebar and session chrome read whether any reminder of one session is
//! live, without loading the catalog.

use std::collections::BTreeMap;

/// Live schedule counts keyed by session id, reduced from catalog snapshots.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionScheduleState {
    active: BTreeMap<String, u64>,
}

impl SessionScheduleState {
    /// Reduce one catalog publication into per-session live counts.
    pub fn reduce(entries: &[super::model::ScheduleCatalogEntry]) -> Self {
        let mut active: BTreeMap<String, u64> = BTreeMap::new();
        for entry in entries {
            if entry.status == super::model::CatalogStatus::Active {
                for session_id in entry.involved_session_ids.iter().map(|id| id.as_str()) {
                    *active.entry(session_id.to_owned()).or_insert(0) += 1;
                }
            }
        }
        Self { active }
    }

    /// Whether one session has at least one live reminder.
    pub fn has_active(&self, session_id: &str) -> bool {
        self.active.get(session_id).is_some_and(|count| *count > 0)
    }

    /// Live reminder count of one session.
    pub fn count(&self, session_id: &str) -> u64 {
        self.active.get(session_id).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u148a::model::*;

    #[test]
    fn counts_active_per_involved_session() {
        let entry = ScheduleCatalogEntry {
            record: ScheduleRecord::At(AtScheduleRecord {
                id: "t".into(),
                title: "t".into(),
                prompt: "p".into(),
                scheduled_at: "2026-07-01T09:00:00.000Z".into(),
            }),
            target: ScheduleTarget::Session {
                session_id: "s1".into(),
            },
            involved_session_ids: vec!["s1".into(), "s2".into()],
            status: CatalogStatus::Active,
            created_at: None,
            updated_at: None,
            execution_active: None,
            delivery_floor_ends_at: None,
            last_delivery: None,
            ended_reason: None,
        };
        let state = SessionScheduleState::reduce(&[entry]);
        assert!(state.has_active("s1"));
        assert!(state.has_active("s2"));
        assert!(!state.has_active("s3"));
    }
}
