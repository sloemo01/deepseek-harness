//! Authoritative Schedule catalog queries and deletion, the complete port of
//! `catalog-source.ts` as a synchronous event reducer.
//!
//! The oracle is a promise-and-closure source; the native port is its
//! synchronous state machine — transport futures resolve outside and their
//! answers feed back as events, so replay and tests drive the exact oracle
//! transition table: same request ordinals, same epoch supersede, same commit
//! batching, same lifecycle guards. This module supersedes the partial
//! reducer in `crate::units::u148a::catalog_source`, whose deletion handling
//! diverges from the oracle (the oracle removes the id from `deleting` at the
//! acknowledgement, not at the confirming read) and which lacks the
//! unsubscribe reset and `retainCreated`; the snapshot and outcome types are
//! shared.

use crate::units::u148a::catalog_source::{CatalogDeleteOutcome, CatalogSnapshot, CatalogStatus};

/// Events the wiring feeds the controller.
#[derive(Debug)]
pub enum CatalogInput<Item> {
    /// The first consumer subscribed: subscriptions to `schedule/changed` and
    /// the connection reset start, and the catalog invalidates.
    FirstSubscribed,
    /// The last consumer unsubscribed: subscriptions dispose, the epoch and
    /// the lifecycle advance, and the deleting list clears.
    LastUnsubscribed,
    /// `schedule/changed` or a connection reset fired: the connection moved,
    /// so the read supersedes whatever is in flight instead of joining it.
    Invalidated,
    /// A consumer asked for a reload, sharing only an in-flight read of its
    /// own commit requested later than `since` (0 shares any such read).
    Retry {
        /// Request ordinal the caller last observed.
        since: u64,
    },
    /// The commit boundary: the oracle clears its batching marker in a
    /// microtask, so requests of one commit share one read. The wiring feeds
    /// this after the synchronous burst of one update flush.
    CommitBoundary,
    /// The remote list call resolved. `ordinal` is the read's request number
    /// and `epoch` the epoch it started in; a resolution out of epoch order is
    /// dropped, exactly like the oracle's `current !== epoch` guard.
    ListResolved {
        /// The read's request ordinal.
        ordinal: u64,
        /// The epoch the read started in.
        epoch: u64,
        /// The list result; `Err` covers transport rejection and Remote failure.
        result: Result<Vec<Item>, ()>,
    },
    /// A consumer asked to delete one reminder.
    Delete {
        /// The reminder shown in this catalog.
        id: String,
    },
    /// The remote deletion call resolved. `started` is the lifecycle the
    /// deletion began in.
    DeleteResolved {
        /// The deleted reminder.
        id: String,
        /// The lifecycle the deletion started in.
        started: u64,
        /// Whether the Host confirmed the deletion; `Err` is a transport
        /// rejection, which does not establish that the durable record changed.
        result: Result<bool, ()>,
    },
    /// Retain a Host-confirmed creation until the next successful catalog
    /// read: the epoch advances so a read started before the creation cannot
    /// replace its acknowledged result.
    RetainCreated {
        /// The created record the Host acknowledged.
        record: Item,
    },
}

/// Effects the wiring performs: the only asynchronous work in the catalog.
#[derive(Debug, PartialEq, Eq)]
pub enum CatalogEffect {
    /// Run the remote `list`; answer with `ListResolved` carrying both numbers.
    RunList {
        /// The read's request ordinal.
        ordinal: u64,
        /// The epoch the read starts in.
        epoch: u64,
    },
    /// Run the remote `remove`; answer with `DeleteResolved` for this id.
    RunDelete {
        /// The reminder to delete.
        id: String,
        /// The lifecycle the deletion starts in.
        started: u64,
    },
}

/// Outcome of one reduction: effects to perform plus synchronous answers.
pub struct Reduction {
    /// Remote work the wiring performs.
    pub effects: Vec<CatalogEffect>,
    /// Set when the reduction's caller synchronously learns the outcome — the
    /// `pending` answer of a duplicate deletion.
    pub delete_outcome: Option<CatalogDeleteOutcome>,
}

/// The catalog controller: one per registration. Identity the oracle requires
/// of its items is the Schedule id.
pub struct CatalogSource<Item> {
    snapshot: CatalogSnapshot<Item>,
    /// Read in flight: its request ordinal.
    in_flight: Option<u64>,
    /// Whether the current burst is inside one commit; the wiring feeds
    /// `CommitBoundary` when the microtask would have run.
    batching: bool,
    /// Stale-resolution guard, advanced by every new read, by the unsubscribe
    /// reset, and by every retained creation.
    epoch: u64,
    /// Deletion lifecycle guard, advanced by subscribe and unsubscribe.
    lifecycle: u64,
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
            batching: false,
            epoch: 0,
            lifecycle: 0,
        }
    }

    /// The current snapshot.
    pub fn snapshot(&self) -> &CatalogSnapshot<Item> {
        &self.snapshot
    }

    /// Reduce one event into the state transition plus its effects.
    pub fn reduce(&mut self, input: CatalogInput<Item>) -> Reduction {
        let mut effects = Vec::new();
        let mut delete_outcome = None;
        match input {
            CatalogInput::FirstSubscribed => {
                self.lifecycle += 1;
                self.refresh(true, 0, &mut effects);
            }
            CatalogInput::LastUnsubscribed => {
                self.epoch += 1;
                self.lifecycle += 1;
                self.in_flight = None;
                self.snapshot.deleting.clear();
            }
            CatalogInput::Invalidated => self.refresh(true, 0, &mut effects),
            CatalogInput::Retry { since } => self.refresh(false, since, &mut effects),
            CatalogInput::CommitBoundary => {
                self.batching = false;
            }
            CatalogInput::ListResolved {
                ordinal,
                epoch,
                result,
            } => {
                // The oracle's guard is the epoch alone: every read advances
                // the epoch when it starts, so an older read's resolution can
                // never arrive in a newer read's epoch.
                if epoch != self.epoch {
                    return Reduction {
                        effects,
                        delete_outcome,
                    };
                }
                if self.in_flight == Some(ordinal) {
                    self.in_flight = None;
                }
                match result {
                    Ok(records) => {
                        self.snapshot.records = records;
                        self.snapshot.status = CatalogStatus::Ready;
                        self.snapshot.settled = true;
                        self.snapshot.read_settled = ordinal;
                    }
                    Err(()) => {
                        self.snapshot.status = CatalogStatus::Error;
                    }
                }
            }
            CatalogInput::Delete { id } => {
                if self.snapshot.deleting.iter().any(|pending| *pending == id) {
                    delete_outcome = Some(CatalogDeleteOutcome::Pending);
                } else {
                    self.snapshot.deleting.push(id.clone());
                    effects.push(CatalogEffect::RunDelete {
                        id,
                        started: self.lifecycle,
                    });
                }
            }
            CatalogInput::DeleteResolved {
                id,
                started,
                result,
            } => {
                if started == self.lifecycle {
                    // The acknowledgement removes the id from the deleting
                    // list, whether or not the deletion was confirmed.
                    self.snapshot.deleting.retain(|pending| *pending != id);
                    match result {
                        Ok(true) => {
                            // The deletion changed the authoritative state, so
                            // the acknowledgement reads again rather than
                            // joining a read that may have been sent before it.
                            self.refresh(true, 0, &mut effects);
                            delete_outcome = Some(CatalogDeleteOutcome::Deleted);
                        }
                        _ => {
                            delete_outcome = Some(CatalogDeleteOutcome::Failed);
                        }
                    }
                } else {
                    // A deletion whose catalog reset underneath it reports its
                    // acknowledgement without touching the new lifecycle's state.
                    delete_outcome = Some(match result {
                        Ok(true) => CatalogDeleteOutcome::Deleted,
                        _ => CatalogDeleteOutcome::Failed,
                    });
                }
            }
            CatalogInput::RetainCreated { record } => {
                // A read started before creation cannot replace its
                // acknowledged result.
                self.epoch += 1;
                if !self.snapshot.records.iter().any(|item| *item == record) {
                    self.snapshot.records.push(record);
                }
            }
        }
        Reduction {
            effects,
            delete_outcome,
        }
    }

    /// The oracle's `refresh`: every request publishes `loading` and advances
    /// the request counter, then either shares the in-flight read of its own
    /// commit or issues a new one.
    fn refresh(&mut self, supersede: bool, since: u64, effects: &mut Vec<CatalogEffect>) {
        self.snapshot.read_request += 1;
        let request = self.snapshot.read_request;
        self.snapshot.status = CatalogStatus::Loading;
        if !supersede
            && self.batching
            && let Some(in_flight) = self.in_flight
            && in_flight > since
        {
            // Requests made in one commit share a single read, so several
            // created-task cards mounting together still send one.
            return;
        }
        if !self.batching {
            self.batching = true;
        }
        self.epoch += 1;
        self.in_flight = Some(request);
        effects.push(CatalogEffect::RunList {
            ordinal: request,
            epoch: self.epoch,
        });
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

    type Source = CatalogSource<String>;

    fn start() -> (Source, Vec<CatalogEffect>) {
        let mut source = Source::new();
        let reduction = source.reduce(CatalogInput::FirstSubscribed);
        (source, reduction.effects)
    }

    #[test]
    fn first_subscription_reads_and_settles() {
        let (mut source, effects) = start();
        assert_eq!(
            effects,
            vec![CatalogEffect::RunList {
                ordinal: 1,
                epoch: 1
            }]
        );
        assert_eq!(source.snapshot().status, CatalogStatus::Loading);
        assert!(!source.snapshot().settled);
        source.reduce(CatalogInput::ListResolved {
            ordinal: 1,
            epoch: 1,
            result: Ok(vec!["a".to_owned()]),
        });
        assert!(source.snapshot().settled);
        assert_eq!(source.snapshot().read_settled, 1);
        assert_eq!(source.snapshot().records, vec!["a".to_owned()]);
        assert_eq!(source.snapshot().status, CatalogStatus::Ready);
    }

    #[test]
    fn stale_and_wrong_epoch_resolutions_are_dropped() {
        let (mut source, _) = start();
        source.reduce(CatalogInput::Invalidated);
        // The ordinal-1 read was superseded: its resolution is dropped even in
        // its own epoch reading, because the epoch advanced with the new read.
        source.reduce(CatalogInput::ListResolved {
            ordinal: 1,
            epoch: 1,
            result: Ok(vec![]),
        });
        assert_eq!(source.snapshot().status, CatalogStatus::Loading);
        source.reduce(CatalogInput::ListResolved {
            ordinal: 2,
            epoch: 2,
            result: Err(()),
        });
        assert_eq!(source.snapshot().status, CatalogStatus::Error);
        // A failed read leaves `settled` and `readSettled` alone.
        assert!(!source.snapshot().settled);
        assert_eq!(source.snapshot().read_settled, 0);
    }

    #[test]
    fn retry_shares_only_within_one_commit() {
        let (mut source, _) = start();
        // Inside the same commit a retry shares the in-flight read.
        let reduction = source.reduce(CatalogInput::Retry { since: 0 });
        assert!(reduction.effects.is_empty());
        // The shared read still advanced the request counter, exactly like the
        // oracle's publish-before-share.
        assert_eq!(source.snapshot().read_request, 2);
        // A caller that has seen the newest request gets a fresh read.
        let reduction = source.reduce(CatalogInput::Retry { since: 2 });
        assert_eq!(
            reduction.effects,
            vec![CatalogEffect::RunList {
                ordinal: 3,
                epoch: 2
            }]
        );
        // After the commit boundary no read is shared.
        source.reduce(CatalogInput::CommitBoundary);
        let reduction = source.reduce(CatalogInput::Retry { since: 0 });
        assert_eq!(
            reduction.effects,
            vec![CatalogEffect::RunList {
                ordinal: 4,
                epoch: 3
            }]
        );
    }

    #[test]
    fn invalidated_reads_supersede_even_within_a_commit() {
        let (mut source, _) = start();
        let reduction = source.reduce(CatalogInput::Invalidated);
        assert_eq!(
            reduction.effects,
            vec![CatalogEffect::RunList {
                ordinal: 2,
                epoch: 2
            }]
        );
    }

    #[test]
    fn delete_pending_acknowledge_and_confirming_read() {
        let (mut source, _) = start();
        source.reduce(CatalogInput::ListResolved {
            ordinal: 1,
            epoch: 1,
            result: Ok(vec!["s1".to_owned()]),
        });
        let reduction = source.reduce(CatalogInput::Delete { id: "s1".into() });
        assert_eq!(
            reduction.effects,
            vec![CatalogEffect::RunDelete {
                id: "s1".into(),
                started: 1
            }]
        );
        let reduction = source.reduce(CatalogInput::Delete { id: "s1".into() });
        assert_eq!(
            reduction.delete_outcome,
            Some(CatalogDeleteOutcome::Pending)
        );
        assert!(reduction.effects.is_empty());
        // The acknowledgement removes the id from deleting immediately and
        // reads again, superseding anything in flight.
        let reduction = source.reduce(CatalogInput::DeleteResolved {
            id: "s1".into(),
            started: 1,
            result: Ok(true),
        });
        assert_eq!(
            reduction.delete_outcome,
            Some(CatalogDeleteOutcome::Deleted)
        );
        assert!(source.snapshot().deleting.is_empty());
        assert_eq!(
            reduction.effects,
            vec![CatalogEffect::RunList {
                ordinal: 2,
                epoch: 2
            }]
        );
    }

    #[test]
    fn failed_and_rejected_deletions_recover_the_entry() {
        let (mut source, _) = start();
        source.reduce(CatalogInput::ListResolved {
            ordinal: 1,
            epoch: 1,
            result: Ok(vec![]),
        });
        for result in [Ok(false), Err(())] {
            source.reduce(CatalogInput::Delete { id: "s2".into() });
            let reduction = source.reduce(CatalogInput::DeleteResolved {
                id: "s2".into(),
                started: 1,
                result: result.clone(),
            });
            assert_eq!(reduction.delete_outcome, Some(CatalogDeleteOutcome::Failed));
            assert!(source.snapshot().deleting.is_empty());
            assert!(reduction.effects.is_empty());
        }
    }

    #[test]
    fn stale_lifecycle_resolution_reports_without_touching_state() {
        let (mut source, _) = start();
        source.reduce(CatalogInput::Delete { id: "s1".into() });
        // The catalog resets underneath the deletion: the lifecycle advances.
        source.reduce(CatalogInput::LastUnsubscribed);
        let reduction = source.reduce(CatalogInput::DeleteResolved {
            id: "s1".into(),
            started: 1,
            result: Ok(true),
        });
        assert_eq!(
            reduction.delete_outcome,
            Some(CatalogDeleteOutcome::Deleted)
        );
        // No refresh and no state mutation in the new lifecycle.
        assert!(reduction.effects.is_empty());
    }

    #[test]
    fn unsubscribe_reset_clears_deleting_and_blocks_inflight() {
        let (mut source, _) = start();
        source.reduce(CatalogInput::Delete { id: "s1".into() });
        source.reduce(CatalogInput::LastUnsubscribed);
        assert!(source.snapshot().deleting.is_empty());
        // The in-flight read's resolution is now out of epoch and dropped.
        source.reduce(CatalogInput::ListResolved {
            ordinal: 1,
            epoch: 1,
            result: Ok(vec!["x".to_owned()]),
        });
        assert!(source.snapshot().records.is_empty());
    }

    #[test]
    fn retained_creation_appends_and_invalidates_inflight_reads() {
        let (mut source, _) = start();
        source.reduce(CatalogInput::ListResolved {
            ordinal: 1,
            epoch: 1,
            result: Ok(vec!["a".to_owned()]),
        });
        source.reduce(CatalogInput::Retry { since: 0 });
        source.reduce(CatalogInput::CommitBoundary);
        source.reduce(CatalogInput::RetainCreated {
            record: "b".to_owned(),
        });
        assert_eq!(
            source.snapshot().records,
            vec!["a".to_owned(), "b".to_owned()]
        );
        // A duplicate retention does not append twice.
        source.reduce(CatalogInput::RetainCreated {
            record: "b".to_owned(),
        });
        assert_eq!(source.snapshot().records.len(), 2);
        // The retention advanced the epoch: the read in flight when the task
        // was created cannot replace the acknowledged result.
        source.reduce(CatalogInput::ListResolved {
            ordinal: 2,
            epoch: 2,
            result: Ok(vec![]),
        });
        assert_eq!(source.snapshot().records.len(), 2);
    }
}
