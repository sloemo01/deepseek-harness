//! Ended-reminder vocabulary and copy, ported from `clear-ended.ts`.
//!
//! Ended reminders linger in the catalog until their final delivery settles,
//! and `clear-ended` removes them as one operation. The copy states what the
//! catalog cannot observe: deliveries already settled, or abandoned because
//! the schedule stopped existing.

use super::model::ScheduleCatalogEntry;
use super::text::Translate;

/// Ended reminders with nothing left to deliver, partitioned from the rest.
pub struct EndedPartition<'a> {
    pub clearable: Vec<&'a ScheduleCatalogEntry>,
    pub retained: Vec<&'a ScheduleCatalogEntry>,
}

/// Ended records separate into those nothing retains — no floor, no delivery
/// in flight — and those the delivery view still reads.
pub fn partition_ended(entries: &[ScheduleCatalogEntry]) -> EndedPartition<'_> {
    let mut partition = EndedPartition {
        clearable: Vec::new(),
        retained: Vec::new(),
    };
    for entry in entries {
        if entry.status == super::model::CatalogStatus::Ended
            && entry.delivery_floor_ends_at.is_none()
            && !entry.execution_active.unwrap_or(false)
        {
            partition.clearable.push(entry);
        } else {
            partition.retained.push(entry);
        }
    }
    partition
}

/// Confirmation copy for the clear-ended action; states the count.
pub fn clear_ended_confirmation(count: u64, t: &dyn Translate) -> String {
    t.t(
        "manager.ended.clear.confirm",
        &[("count", count.to_string())],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u148a::model::*;

    fn entry(
        status: CatalogStatus,
        floor: Option<&str>,
        active: Option<bool>,
    ) -> ScheduleCatalogEntry {
        ScheduleCatalogEntry {
            record: ScheduleRecord::At(AtScheduleRecord {
                id: "t".into(),
                title: "t".into(),
                prompt: "p".into(),
                scheduled_at: "2026-07-01T09:00:00.000Z".into(),
            }),
            target: ScheduleTarget::Session {
                session_id: "s".into(),
            },
            involved_session_ids: vec![],
            status,
            created_at: None,
            updated_at: None,
            execution_active: active,
            delivery_floor_ends_at: floor.map(str::to_owned),
            last_delivery: None,
            ended_reason: None,
        }
    }

    #[test]
    fn partitions_clearable_from_retained() {
        let entries = vec![
            entry(CatalogStatus::Ended, None, None),
            entry(CatalogStatus::Ended, Some("2026-07-02T00:00:00.000Z"), None),
            entry(CatalogStatus::Ended, None, Some(true)),
            entry(CatalogStatus::Active, None, None),
        ];
        let partition = partition_ended(&entries);
        assert_eq!(partition.clearable.len(), 1);
        assert_eq!(partition.retained.len(), 3);
    }
}
