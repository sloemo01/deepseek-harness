//! One Session's scheduled-task facts, ported from `session-schedule-state.ts`.

use crate::units::u148a::catalog_source::CatalogSnapshot;
use crate::units::u148a::model::{CatalogStatus, ScheduleCatalogEntry, ScheduleTarget};

/// One Session's active scheduled tasks as projected from the shared Host catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionScheduleFacts {
    /// Whether the settled catalog holds at least one active task for the Session.
    pub has_active: bool,
    /// Active tasks of the Session in catalog order; empty unless the read settled.
    pub records: Vec<ScheduleCatalogEntry>,
}

impl SessionScheduleFacts {
    pub const fn empty() -> Self {
        Self {
            has_active: false,
            records: Vec::new(),
        }
    }
}

fn fixed_target_session(record: &ScheduleCatalogEntry) -> Option<&str> {
    match &record.target {
        ScheduleTarget::Session { session_id } | ScheduleTarget::NewOnce { session_id, .. } => {
            Some(session_id)
        }
        ScheduleTarget::New { .. } => None,
    }
}

/// Select active tasks whose fixed delivery target is this Session.
///
/// Refreshes use the last successful catalog, so the clock stays visible while
/// a delivery-triggered read is pending.
pub fn select_session_schedule_facts(
    snapshot: &CatalogSnapshot<ScheduleCatalogEntry>,
    session_id: &str,
) -> SessionScheduleFacts {
    if !snapshot.settled {
        return SessionScheduleFacts::empty();
    }
    let records: Vec<_> = snapshot
        .records
        .iter()
        .filter(|record| {
            record.status == CatalogStatus::Active
                && fixed_target_session(record) == Some(session_id)
        })
        .cloned()
        .collect();
    SessionScheduleFacts {
        has_active: !records.is_empty(),
        records,
    }
}

/// Compare two projections so a row keeps its previous render while its own
/// active tasks are unchanged, even when another Session's tasks move.
///
/// Rust has no object-identity semantics for replayed JSON records; structural
/// equality is the stable equivalent at this boundary.
pub fn same_session_schedule_facts(
    left: &SessionScheduleFacts,
    right: &SessionScheduleFacts,
) -> bool {
    left.has_active == right.has_active && left.records == right.records
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u148a::catalog_source::CatalogStatus as QueryStatus;
    use crate::units::u148a::model::*;

    fn entry(target: ScheduleTarget, status: CatalogStatus) -> ScheduleCatalogEntry {
        ScheduleCatalogEntry {
            record: ScheduleRecord::At(AtScheduleRecord {
                id: "task".into(),
                title: "Task".into(),
                prompt: "Prompt".into(),
                scheduled_at: "2026-07-01T09:00:00.000Z".into(),
            }),
            target,
            involved_session_ids: vec!["other".into()],
            status,
            created_at: None,
            updated_at: None,
            execution_active: None,
            delivery_floor_ends_at: None,
            last_delivery: None,
            ended_reason: None,
        }
    }

    fn snapshot(
        settled: bool,
        records: Vec<ScheduleCatalogEntry>,
    ) -> CatalogSnapshot<ScheduleCatalogEntry> {
        CatalogSnapshot {
            records,
            status: QueryStatus::Ready,
            deleting: vec![],
            settled,
            read_request: 1,
            read_settled: 1,
        }
    }

    #[test]
    fn unsettled_catalog_has_empty_projection() {
        let facts = select_session_schedule_facts(
            &snapshot(
                false,
                vec![entry(
                    ScheduleTarget::Session {
                        session_id: "s".into(),
                    },
                    CatalogStatus::Active,
                )],
            ),
            "s",
        );
        assert!(!facts.has_active);
        assert!(facts.records.is_empty());
    }

    #[test]
    fn fixed_targets_select_and_new_targets_do_not() {
        let session = entry(
            ScheduleTarget::Session {
                session_id: "s".into(),
            },
            CatalogStatus::Active,
        );
        let new_once = entry(
            ScheduleTarget::NewOnce {
                session_id: "s".into(),
                create: ScheduleSessionCreateSpec::default(),
            },
            CatalogStatus::Active,
        );
        let new = entry(
            ScheduleTarget::New {
                create: ScheduleSessionCreateSpec::default(),
            },
            CatalogStatus::Active,
        );
        let paused = entry(
            ScheduleTarget::Session {
                session_id: "s".into(),
            },
            CatalogStatus::Paused,
        );
        let facts = select_session_schedule_facts(
            &snapshot(true, vec![session, new_once, new, paused]),
            "s",
        );
        assert!(facts.has_active);
        assert_eq!(facts.records.len(), 2);
    }

    #[test]
    fn comparison_is_stable_for_same_records() {
        let one = SessionScheduleFacts::empty();
        let two = SessionScheduleFacts::empty();
        assert!(same_session_schedule_facts(&one, &two));
    }
}
