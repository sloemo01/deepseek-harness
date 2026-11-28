//! Turn-aligned page cuts over buffered Session entries.

use crate::units::u003::events::SessionEventLikeEntry;
use crate::units::u003::wire::SessionHistoryRecord;

/// Minimum messages and Turn starts one page covers, as the Host pages history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageRule {
    pub min_messages: usize,
    pub min_turns: usize,
}

/// Event-type view required by the paging fold.
pub trait PageEntry {
    fn event_type(&self) -> &str;
}

impl PageEntry for SessionEventLikeEntry {
    fn event_type(&self) -> &str {
        self.event_type()
    }
}

impl PageEntry for SessionHistoryRecord {
    fn event_type(&self) -> &str {
        &self.event.event_type
    }
}

/// Find where the last page of `entries` starts: the latest `turn/start` at or
/// before which the page holds at least `minMessages` user or assistant messages
/// and crosses at least `minTurns` Turn starts.
pub fn tail_page_start<E: PageEntry>(entries: &[E], rule: Option<PageRule>) -> usize {
    let Some(rule) = rule else { return 0 };
    let mut messages = 0usize;
    let mut turns = 0usize;
    for index in (1..entries.len()).rev() {
        let kind = entries[index].event_type();
        if matches!(kind, "user/message" | "assistant/message") {
            messages += 1;
        }
        if kind != "turn/start" {
            continue;
        }
        turns += 1;
        if messages >= rule.min_messages && turns >= rule.min_turns {
            return index;
        }
    }
    0
}

/// Whether a window entry is a durable event rather than a transient Assistant chunk.
pub fn is_durable_entry(entry: &SessionEventLikeEntry) -> bool {
    matches!(entry, SessionEventLikeEntry::Event(_))
}

#[cfg(test)]
mod tests {
    use super::{PageRule, tail_page_start};
    use crate::units::u003::wire::{SessionHistoryRecord, SessionWireEvent};
    use serde_json::json;

    fn record(seq: i64, kind: &str) -> SessionHistoryRecord {
        SessionHistoryRecord {
            event: SessionWireEvent {
                event_type: kind.into(),
                seq,
                time: 0,
                data: json!({}),
                ignorable: None,
                source_event_seqs: None,
                surface_op: None,
            },
        }
    }

    #[test]
    fn cuts_at_latest_turn_satisfying_both_minima() {
        let entries = vec![
            record(0, "turn/start"),
            record(1, "user/message"),
            record(2, "assistant/message"),
            record(3, "turn/start"),
            record(4, "user/message"),
            record(5, "assistant/message"),
        ];
        assert_eq!(
            tail_page_start(
                &entries,
                Some(PageRule {
                    min_messages: 2,
                    min_turns: 1,
                })
            ),
            3
        );
        assert_eq!(
            tail_page_start(
                &entries,
                Some(PageRule {
                    min_messages: 4,
                    min_turns: 2,
                })
            ),
            0
        );
    }
}
