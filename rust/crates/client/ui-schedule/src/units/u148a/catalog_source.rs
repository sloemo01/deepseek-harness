//! Authoritative Schedule catalog queries and deletion, ported from the
//! oracle's `catalog-source.ts` reactive source as a synchronous
//! event-reducer controller. Transport futures resolve outside; the reducer
//! itself is the oracle's synchronous state machine: same request ordinals,
//! same sharing rule, same publish points.

use super::model::ScheduleDeleteResult;

/// How one deletion settled; the wiring reports it as a transient notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogDeleteOutcome {
    Deleted,
    Failed,
    Pending,
}

/// Query and mutation state exposed to a catalog component.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogSnapshot<Item> {
    pub records: Vec<Item>,
    pub status: CatalogStatus,
    pub deleting: Vec<String>,
    /// Whether an authoritative list read has ever succeeded.
    pub settled: bool,
    /// Count of reads this source has been asked for.
    pub read_request: u64,
    /// Ordinal of the read whose result the current records came from.
    pub read_settled: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogStatus {
    Loading,
    Ready,
    Error,
}

/// Events the wiring feeds the controller.
#[derive(Debug)]
pub enum CatalogEvent<Item> {
    /// A consumer subscribed; requests the initial read.
    Start,
    /// `schedule/changed` or a connection reset fired.
    Invalidated,
    /// A consumer asked for a reload, sharing only a read requested later
    /// than `since` (0 shares any read in flight).
    Retry { since: u64 },
    /// The remote list call resolved. `ordinal` is the read's own number; a
    /// resolution out of order is dropped.
    ListResolved {
        ordinal: u64,
        result: Result<Vec<Item>, ()>,
    },
    /// A consumer asked to delete one reminder.
    Delete { id: String },
    /// The remote deletion call resolved.
    DeleteResolved {
        id: String,
        result: Result<ScheduleDeleteResult, ()>,
    },
}

/// Effects the wiring performs: the only asynchronous work in the catalog.
#[derive(Debug, PartialEq, Eq)]
pub enum CatalogEffect {
    /// Run the remote `list`; answer with `ListResolved` carrying this ordinal.
    RunList { ordinal: u64 },
    /// Run the remote `remove`; answer with `DeleteResolved` for this id.
    RunDelete { id: String },
}

/// Outcome of one reduction: republished snapshot plus effects to perform.
pub struct Reduction<Item> {
    pub effects: Vec<CatalogEffect>,
    /// Set when the reduction's caller synchronously learns the outcome — the
    /// `pending` answer of a duplicate deletion.
    pub delete_outcome: Option<CatalogDeleteOutcome>,
    marker: std::marker::PhantomData<Item>,
}

/// The catalog controller: one per registration, subscriptions follow its
/// consumer subscribers (the wiring starts/stops `subscribeChanged` and
/// `subscribeReset` with `Start` and disposal).
pub struct CatalogSource<Item> {
    snapshot: CatalogSnapshot<Item>,
    /// Read currently in flight, or `None`; records the ordinal of the request
    /// that started it.
    in_flight: Option<u64>,
    /// Deletions completed but not yet republished by the confirming read —
    /// the oracle refreshes the catalog after each acknowledgement, so the
    /// confirming list resolution supersedes this set.
    pending_refresh: bool,
}

impl<Item: Clone + PartialEq> CatalogSource<Item> {
    /// Initial state: loading, nothing read.
    pub fn new() -> Self {
        Self {
            snapshot: CatalogSnapshot {
                records: Vec::new(),
                status: CatalogStatus::Loading,
                deleting: Vec::new(),
                settled: false,
                read_request: 0,
                read_settled: 0,
            },
            in_flight: None,
            pending_refresh: false,
        }
    }

    /// The current snapshot.
    pub fn snapshot(&self) -> &CatalogSnapshot<Item> {
        &self.snapshot
    }

    /// Request ordinal a created-task card records at mount.
    pub fn read_request(&self) -> u64 {
        self.snapshot.read_request
    }

    fn request_read(&mut self, effects: &mut Vec<CatalogEffect>) {
        self.snapshot.read_request += 1;
        let ordinal = self.snapshot.read_request;
        self.in_flight = Some(ordinal);
        self.snapshot.status = CatalogStatus::Loading;
        effects.push(CatalogEffect::RunList { ordinal });
    }

    /// Reduce one event into the state transition plus its effects.
    pub fn reduce(&mut self, event: CatalogEvent<Item>) -> Reduction<Item> {
        let mut effects = Vec::new();
        let mut delete_outcome = None;
        match event {
            CatalogEvent::Start | CatalogEvent::Invalidated => self.request_read(&mut effects),
            CatalogEvent::Retry { since } => {
                let shareable = self.in_flight.is_some_and(|ordinal| ordinal > since);
                if !shareable {
                    self.request_read(&mut effects);
                }
            }
            CatalogEvent::ListResolved { ordinal, result } => {
                if self.in_flight == Some(ordinal) {
                    self.in_flight = None;
                    match result {
                        Ok(records) => {
                            self.snapshot.records = records;
                            self.snapshot.status = CatalogStatus::Ready;
                            self.snapshot.settled = true;
                            self.snapshot.read_settled = ordinal;
                            // Confirmed deletions leave the deleting list only
                            // once the confirming read has published.
                            self.snapshot.deleting.clear();
                            self.pending_refresh = false;
                        }
                        Err(()) => {
                            self.snapshot.status = CatalogStatus::Error;
                        }
                    }
                }
            }
            CatalogEvent::Delete { id } => {
                if self.snapshot.deleting.iter().any(|pending| *pending == id) {
                    delete_outcome = Some(CatalogDeleteOutcome::Pending);
                } else {
                    self.snapshot.deleting.push(id.clone());
                    effects.push(CatalogEffect::RunDelete { id });
                }
            }
            CatalogEvent::DeleteResolved { id, result } => {
                match result {
                    Ok(super::model::ScheduleDeleteResult::Deleted { .. }) => {
                        // The confirming list read publishes the removal; the
                        // oracle's source requests it as part of the
                        // acknowledgement path.
                        self.pending_refresh = true;
                        self.request_read(&mut effects);
                        delete_outcome = Some(CatalogDeleteOutcome::Deleted);
                    }
                    _ => {
                        self.snapshot.deleting.retain(|pending| *pending != id);
                        delete_outcome = Some(CatalogDeleteOutcome::Failed);
                    }
                }
            }
        }
        Reduction {
            effects,
            delete_outcome,
            marker: std::marker::PhantomData,
        }
    }
}

impl<Item: Clone + PartialEq> Default for CatalogSource<Item> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_read_settles() {
        let mut source: CatalogSource<String> = CatalogSource::new();
        let reduction = source.reduce(CatalogEvent::Start);
        assert_eq!(
            reduction.effects,
            vec![CatalogEffect::RunList { ordinal: 1 }]
        );
        assert_eq!(source.snapshot().status, CatalogStatus::Loading);
        let reduction = source.reduce(CatalogEvent::ListResolved {
            ordinal: 1,
            result: Ok(vec!["a".to_owned()]),
        });
        assert!(reduction.effects.is_empty());
        assert!(source.snapshot().settled);
        assert_eq!(source.snapshot().read_settled, 1);
        assert_eq!(source.snapshot().records, vec!["a".to_owned()]);
        assert_eq!(source.snapshot().status, CatalogStatus::Ready);
    }

    #[test]
    fn stale_resolution_is_dropped() {
        let mut source: CatalogSource<String> = CatalogSource::new();
        source.reduce(CatalogEvent::Start);
        source.reduce(CatalogEvent::Invalidated);
        source.reduce(CatalogEvent::ListResolved {
            ordinal: 1,
            result: Ok(vec![]),
        });
        assert_eq!(source.snapshot().status, CatalogStatus::Loading);
        source.reduce(CatalogEvent::ListResolved {
            ordinal: 2,
            result: Err(()),
        });
        assert_eq!(source.snapshot().status, CatalogStatus::Error);
    }

    #[test]
    fn retry_shares_read_after_since() {
        let mut source: CatalogSource<String> = CatalogSource::new();
        source.reduce(CatalogEvent::Start);
        // since=0 shares the in-flight read.
        let reduction = source.reduce(CatalogEvent::Retry { since: 0 });
        assert!(reduction.effects.is_empty());
        // since=1 requires a read requested later than ordinal 1: a fresh one.
        let reduction = source.reduce(CatalogEvent::Retry { since: 1 });
        assert_eq!(
            reduction.effects,
            vec![CatalogEffect::RunList { ordinal: 2 }]
        );
    }

    #[test]
    fn delete_pending_then_confirms() {
        let mut source: CatalogSource<String> = CatalogSource::new();
        source.reduce(CatalogEvent::Start);
        source.reduce(CatalogEvent::ListResolved {
            ordinal: 1,
            result: Ok(vec![]),
        });
        let reduction = source.reduce(CatalogEvent::Delete { id: "s1".into() });
        assert_eq!(
            reduction.effects,
            vec![CatalogEffect::RunDelete { id: "s1".into() }]
        );
        let reduction = source.reduce(CatalogEvent::Delete { id: "s1".into() });
        assert_eq!(
            reduction.delete_outcome,
            Some(CatalogDeleteOutcome::Pending)
        );
        let reduction = source.reduce(CatalogEvent::DeleteResolved {
            id: "s1".into(),
            result: Ok(ScheduleDeleteResult::Deleted { id: "s1".into() }),
        });
        assert_eq!(
            reduction.delete_outcome,
            Some(CatalogDeleteOutcome::Deleted)
        );
        assert_eq!(
            reduction.effects,
            vec![CatalogEffect::RunList { ordinal: 2 }]
        );
        source.reduce(CatalogEvent::ListResolved {
            ordinal: 2,
            result: Ok(vec![]),
        });
        assert!(source.snapshot().deleting.is_empty());
    }

    #[test]
    fn failed_delete_recovers_entry() {
        let mut source: CatalogSource<String> = CatalogSource::new();
        source.reduce(CatalogEvent::Start);
        source.reduce(CatalogEvent::ListResolved {
            ordinal: 1,
            result: Ok(vec![]),
        });
        source.reduce(CatalogEvent::Delete { id: "s1".into() });
        let reduction = source.reduce(CatalogEvent::DeleteResolved {
            id: "s1".into(),
            result: Err(()),
        });
        assert_eq!(reduction.delete_outcome, Some(CatalogDeleteOutcome::Failed));
        assert!(source.snapshot().deleting.is_empty());
    }
}
