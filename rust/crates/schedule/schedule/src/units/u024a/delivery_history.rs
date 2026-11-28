//! Saved delivery retention and identity-based pagination without Session
//! reads, ported from `packages/schedule/schedule/src/delivery-history.ts`.

use crate::units::u024a::storage::ScheduleTask;
use crate::units::u024a::types::ScheduleDeliveryRecord;
use crate::units::u024a::types::{
    DeliveryRetentionBounds, ScheduleDeliveryHistoryMiss, ScheduleDeliveryHistoryPage,
    ScheduleDeliveryHistoryRequest, ScheduleDeliveryHistoryResult, ScheduleDeliveryReceipt,
};

/// Milliseconds in one day, the unit the retention window is stated in.
const DAY_MS: f64 = 86_400_000.0;

fn parse_instant(text: &str) -> i64 {
    crate::units::u024a::domain::parse_canonical(text)
}

/// Retained delivery history of one task after appending.
pub struct AppendedDelivery {
    pub last_delivery: ScheduleDeliveryReceipt,
    pub records: Vec<ScheduleDeliveryRecord>,
    pub earlier_records_unavailable: bool,
    pub earlier_records_pruned: bool,
}

/// Prepare one real inbox acknowledgment for the same task write as its status and target.
///
/// Prunes to the configured window and record cap here, on the only write path,
/// so a task record does not grow with every acknowledgment.
pub fn append_delivery(
    task: &ScheduleTask,
    receipt: &ScheduleDeliveryReceipt,
    bounds: DeliveryRetentionBounds,
) -> AppendedDelivery {
    let history = &task.delivery_history;
    let mut appended: Vec<ScheduleDeliveryRecord> = history.records.clone();
    appended.push(ScheduleDeliveryRecord {
        scheduled_at: receipt.scheduled_at.clone(),
        delivered_at: receipt.delivered_at.clone(),
        message_id: receipt.message_id.clone(),
        target_session_id: receipt.target_session_id.clone(),
        prompt: Some(task.record.prompt().to_owned()),
    });
    let floor = parse_instant(&receipt.delivered_at) as f64 - bounds.days * DAY_MS;
    let windowed: Vec<ScheduleDeliveryRecord> = appended
        .iter()
        .filter(|record| parse_instant(&record.delivered_at) as f64 >= floor)
        .cloned()
        .collect();
    let retained: Vec<ScheduleDeliveryRecord> = if windowed.len() > bounds.records {
        windowed[windowed.len() - bounds.records..].to_vec()
    } else {
        windowed
    };
    let pruned = retained.len() != appended.len();
    AppendedDelivery {
        last_delivery: receipt.clone(),
        records: retained,
        earlier_records_unavailable: history.earlier_records_unavailable || pruned,
        earlier_records_pruned: history.earlier_records_pruned || pruned,
    }
}

/// Read one newest-first page in append order, independent of wall-clock ordering.
pub fn delivery_history_page(
    task: &ScheduleTask,
    request: &ScheduleDeliveryHistoryRequest,
    retention: DeliveryRetentionBounds,
) -> ScheduleDeliveryHistoryResult {
    let history = &task.delivery_history;
    let end = match &request.before {
        None => history.records.len(),
        Some(before) => match history
            .records
            .iter()
            .position(|record| &record.message_id == before)
        {
            Some(position) => position,
            None => {
                return ScheduleDeliveryHistoryResult::Miss(ScheduleDeliveryHistoryMiss {
                    id: request.id.clone(),
                    code: "delivery_cursor_not_found",
                });
            }
        },
    };
    let start = end.saturating_sub(request.limit);
    let mut records: Vec<ScheduleDeliveryRecord> = history.records[start..end].to_vec();
    records.reverse();
    let oldest_id = records.last().map(|record| record.message_id.clone());
    ScheduleDeliveryHistoryResult::Page(Box::new(ScheduleDeliveryHistoryPage {
        id: request.id.clone(),
        records,
        earlier_records_unavailable: history.earlier_records_unavailable,
        earlier_records_pruned: history.earlier_records_pruned,
        retention,
        next_before: if start > 0 { oldest_id } else { None },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u024a::storage::{DeliveryHistory, ScheduleTask};
    use crate::units::u024a::types::ScheduleTarget;

    fn receipt(message: &str, delivered: &str) -> ScheduleDeliveryReceipt {
        ScheduleDeliveryReceipt {
            scheduled_at: "2024-01-01T00:00:00.000Z".to_owned(),
            delivered_at: delivered.to_owned(),
            message_id: message.to_owned(),
            target_session_id: "session-1".to_owned(),
        }
    }

    fn task(records: Vec<ScheduleDeliveryRecord>) -> ScheduleTask {
        ScheduleTask {
            record: crate::units::u024a::types::ScheduleRecord::At(
                crate::units::u024a::types::AtScheduleRecord {
                    id: "sched-1".to_owned(),
                    kind: "at".to_owned(),
                    title: "t".to_owned(),
                    prompt: "p".to_owned(),
                    scheduled_at: "2024-01-01T00:00:00.000Z".to_owned(),
                },
            ),
            target: ScheduleTarget::Session {
                session_id: "session-1".to_owned(),
            },
            involved_session_ids: vec!["session-1".to_owned()],
            status: "active",
            created_at: None,
            updated_at: None,
            last_delivery: records.last().map(|record| ScheduleDeliveryReceipt {
                scheduled_at: record.scheduled_at.clone(),
                delivered_at: record.delivered_at.clone(),
                message_id: record.message_id.clone(),
                target_session_id: record.target_session_id.clone(),
            }),
            delivery_history: DeliveryHistory {
                records,
                earlier_records_unavailable: false,
                earlier_records_pruned: false,
            },
            pending_delivery: None,
        }
    }

    #[test]
    fn pagination_walks_backwards() {
        let records: Vec<ScheduleDeliveryRecord> = (1..=5)
            .map(|index| ScheduleDeliveryRecord {
                scheduled_at: "2024-01-01T00:00:00.000Z".to_owned(),
                delivered_at: format!("2024-01-0{index}T00:00:00.000Z"),
                message_id: format!("m{index}"),
                target_session_id: "session-1".to_owned(),
                prompt: Some("p".to_owned()),
            })
            .collect();
        let task = task(records);
        let result = delivery_history_page(
            &task,
            &ScheduleDeliveryHistoryRequest {
                id: "sched-1".to_owned(),
                limit: 2,
                before: None,
            },
            DeliveryRetentionBounds {
                days: 30.0,
                records: 50,
            },
        );
        let ScheduleDeliveryHistoryResult::Page(page) = result else {
            panic!("expected a page");
        };
        assert_eq!(page.records[0].message_id, "m5");
        assert_eq!(page.records[1].message_id, "m4");
        assert_eq!(page.next_before.as_deref(), Some("m4"));
        let second = delivery_history_page(
            &task,
            &ScheduleDeliveryHistoryRequest {
                id: "sched-1".to_owned(),
                limit: 2,
                before: Some("m4".to_owned()),
            },
            DeliveryRetentionBounds {
                days: 30.0,
                records: 50,
            },
        );
        let ScheduleDeliveryHistoryResult::Page(page) = second else {
            panic!("expected a page");
        };
        assert_eq!(page.records[0].message_id, "m3");
        assert_eq!(page.next_before.as_deref(), Some("m2"));
    }

    #[test]
    fn missing_cursor_is_a_miss() {
        let task = task(Vec::new());
        let result = delivery_history_page(
            &task,
            &ScheduleDeliveryHistoryRequest {
                id: "sched-1".to_owned(),
                limit: 2,
                before: Some("absent".to_owned()),
            },
            DeliveryRetentionBounds {
                days: 30.0,
                records: 50,
            },
        );
        assert!(matches!(
            result,
            ScheduleDeliveryHistoryResult::Miss(ScheduleDeliveryHistoryMiss {
                code: "delivery_cursor_not_found",
                ..
            })
        ));
    }

    #[test]
    fn append_prunes_to_record_cap() {
        let existing: Vec<ScheduleDeliveryRecord> = (1..=3)
            .map(|index| ScheduleDeliveryRecord {
                scheduled_at: "2024-01-01T00:00:00.000Z".to_owned(),
                delivered_at: format!("2024-01-0{index}T00:00:00.000Z"),
                message_id: format!("m{index}"),
                target_session_id: "session-1".to_owned(),
                prompt: Some("p".to_owned()),
            })
            .collect();
        let task = task(existing);
        let receipt = receipt("m4", "2024-01-04T00:00:00.000Z");
        let appended = append_delivery(
            &task,
            &receipt,
            DeliveryRetentionBounds {
                days: 30.0,
                records: 2,
            },
        );
        assert_eq!(appended.records.len(), 2);
        assert_eq!(appended.records[0].message_id, "m3");
        assert!(appended.earlier_records_unavailable);
        assert!(appended.earlier_records_pruned);
    }

    #[test]
    fn append_prunes_to_window() {
        let existing = vec![ScheduleDeliveryRecord {
            scheduled_at: "2024-01-01T00:00:00.000Z".to_owned(),
            delivered_at: "2024-01-01T00:00:00.000Z".to_owned(),
            message_id: "old".to_owned(),
            target_session_id: "session-1".to_owned(),
            prompt: Some("p".to_owned()),
        }];
        let task = task(existing);
        let receipt = receipt("new", "2024-01-10T00:00:00.000Z");
        let appended = append_delivery(
            &task,
            &receipt,
            DeliveryRetentionBounds {
                days: 5.0,
                records: 50,
            },
        );
        assert_eq!(appended.records.len(), 1);
        assert_eq!(appended.records[0].message_id, "new");
    }
}
