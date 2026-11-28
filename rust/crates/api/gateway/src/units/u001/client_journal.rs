//! Cursor, page, and live-tail coordination over a reconnecting Remote stream.
//!
//! This is the native Rust port of the journal supervisor in
//! `client/journal-stream.ts`: opening snapshot first, exact cursor reachability,
//! live append continuity, history prepend filtering, gap repair through pages,
//! notification queuing during repair, generation supersession, and terminal
//! protocol violations.

use crate::units::u001::error::RemoteFailure;
use crate::units::u001::remote_stream::{
    ConnectionGenerationFacade, RemoteStream, RemoteStreamItem, RemoteStreamOptions,
    remote_stream_carrier_error,
};
use crate::units::u001::types::CancelToken;
use futures::StreamExt;
use futures::future::BoxFuture;
use futures::stream::BoxStream;
use std::cmp::Ordering;
use std::fmt::Debug;
use std::sync::{Arc, Mutex};

fn violation(message: impl Into<String>) -> RemoteFailure {
    RemoteFailure::new("gateway/internal", message)
}

/// Transport-neutral opening snapshot, durable entry, or cursorless notification.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteJournalFrame<Entry, Cursor, Page, Notification> {
    /// Opening cursor and complete page of a generation.
    Opened { cursor: Cursor, page: Page },
    /// Live durable entry.
    Entry { entry: Entry },
    /// Cursorless domain notification.
    Notification { notification: Notification },
}

/// One journal-window update or cursorless domain notification.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteJournalChange<Page, Entry, Notification> {
    /// Replace the active window with a complete page and filtered entries.
    Replace {
        page: Page,
        entries: Vec<Entry>,
        has_more: bool,
    },
    /// Prepend entries older than the active window.
    Prepend {
        page: Page,
        entries: Vec<Entry>,
        has_more: bool,
    },
    /// Append one contiguous live entry.
    Append { entry: Entry },
    /// Publish a cursorless notification.
    Notification { notification: Notification },
}

/// Domain-owned cursor algebra, page access, and publication sinks.
pub trait JournalOps: Send + Sync + 'static {
    /// Complete journal page.
    type Page: Clone + Send + Sync + 'static;
    /// Durable journal entry.
    type Entry: Clone + Send + Sync + 'static;
    /// Opaque monotone cursor.
    type Cursor: Clone + Send + Sync + 'static;
    /// Opening/repair page request.
    type PageRequest: Clone + Send + Sync + 'static;
    /// Cursorless notification.
    type Notification: Clone + Send + Sync + 'static;

    /// Diagnostic stream name used in protocol failures.
    fn name(&self) -> &str;
    /// Cursor representing a journal with no entries.
    fn empty_cursor(&self) -> Self::Cursor;
    /// Ordered entries carried by one page.
    fn entries(&self, page: &Self::Page) -> Vec<Self::Entry>;
    /// Whether an older page exists.
    fn has_more(&self, page: &Self::Page) -> bool;
    /// Inclusive first durable cursor covered by one entry.
    fn first(&self, entry: &Self::Entry) -> Self::Cursor;
    /// Inclusive final cursor covered by one entry.
    fn last(&self, entry: &Self::Entry) -> Self::Cursor;
    /// Cursor ordering.
    fn compare(&self, left: &Self::Cursor, right: &Self::Cursor) -> Ordering;
    /// Whether `right` immediately follows `left`.
    fn follows(&self, left: &Self::Cursor, right: &Self::Cursor) -> bool;
    /// Open one physical journal generation.
    fn follow(
        &self,
        request: Self::PageRequest,
        signal: CancelToken,
    ) -> BoxStream<
        'static,
        Result<
            RemoteJournalFrame<Self::Entry, Self::Cursor, Self::Page, Self::Notification>,
            RemoteFailure,
        >,
    >;
    /// Read one page ending exactly at `through`.
    fn read_page(
        &self,
        request: Self::PageRequest,
        through: Self::Cursor,
        signal: CancelToken,
    ) -> BoxFuture<'static, Result<Self::Page, RemoteFailure>>;
    /// Convert the initial request into the repair-window request.
    fn repair_request(&self, initial: &Self::PageRequest) -> Self::PageRequest;
    /// Apply one complete journal-window change or cursorless notification.
    fn publish(&self, change: RemoteJournalChange<Self::Page, Self::Entry, Self::Notification>);
    /// Observe a retryable carrier loss before reconnection.
    fn carrier_failed(&self, error: RemoteFailure) {
        let _ = error;
    }
    /// Publish a terminal stream, page, or protocol failure after opening.
    fn failed(&self, error: RemoteFailure);
}

type FrameFor<O> = RemoteJournalFrame<
    <O as JournalOps>::Entry,
    <O as JournalOps>::Cursor,
    <O as JournalOps>::Page,
    <O as JournalOps>::Notification,
>;

type ItemFor<O> = RemoteStreamItem<FrameFor<O>>;

struct Window<O: JournalOps> {
    first_cursor: Option<O::Cursor>,
    last_cursor: Option<O::Cursor>,
}

/// Owning supervisor for one addressed journal stream.
pub struct RemoteJournalStream<O: JournalOps> {
    ops: Arc<O>,
    initial_request: O::PageRequest,
    stream: Mutex<Option<RemoteStream<FrameFor<O>>>>,
    lifetime: CancelToken,
    window: Arc<Mutex<Window<O>>>,
    consumer: Mutex<Option<tokio::task::JoinHandle<()>>>,
    disposed: CancelToken,
}

impl<O: JournalOps> RemoteJournalStream<O> {
    /// Construct the supervisor and start consuming. `restart` and page reads may
    /// continue through this owner while the receiver remains inside the consumer.
    pub fn new(
        connection: Arc<dyn ConnectionGenerationFacade>,
        ops: Arc<O>,
        initial_request: O::PageRequest,
    ) -> Arc<Self> {
        let follow_ops = Arc::clone(&ops);
        let follow_request = initial_request.clone();
        let name = ops.name().to_owned();
        let carrier_ops = Arc::clone(&ops);
        let ended_name = ops.name().to_owned();
        let stream = RemoteStream::new(
            connection,
            RemoteStreamOptions {
                name: ops.name().to_owned(),
                open: Arc::new(move |signal| follow_ops.follow(follow_request.clone(), signal)),
                ended: Arc::new(move |accepted| {
                    if accepted {
                        remote_stream_carrier_error(format!(
                            "{ended_name} ended without a terminal result"
                        ))
                    } else {
                        violation(format!("{ended_name} ended before its opening cursor"))
                    }
                }),
                carrier_failed: Some(Arc::new(move |error| carrier_ops.carrier_failed(error))),
            },
        );
        let lifetime = stream.signal();
        let owner = Arc::new(Self {
            ops,
            initial_request,
            stream: Mutex::new(Some(stream)),
            lifetime,
            window: Arc::new(Mutex::new(Window {
                first_cursor: None,
                last_cursor: None,
            })),
            consumer: Mutex::new(None),
            disposed: CancelToken::new(),
        });
        let task_owner = Arc::clone(&owner);
        let task = tokio::spawn(async move { task_owner.consume().await });
        if let Ok(mut slot) = owner.consumer.lock() {
            *slot = Some(task);
        }
        let _ = name;
        owner
    }

    /// Cancellation lifetime shared by the stream and sibling page requests.
    pub fn signal(&self) -> CancelToken {
        self.lifetime.clone()
    }

    /// Replace the active physical generation while retaining the published window.
    pub fn restart(&self) {
        if let Ok(stream) = self.stream.lock() {
            if let Some(stream) = stream.as_ref() {
                stream.restart();
            }
        }
    }

    /// Read and publish entries older than the current first cursor.
    pub async fn load_older_page(&self) -> Result<(), RemoteFailure> {
        let first = self
            .window
            .lock()
            .ok()
            .and_then(|window| window.first_cursor.clone());
        let through = first.unwrap_or_else(|| self.ops.empty_cursor());
        let page = self
            .ops
            .read_page(self.initial_request.clone(), through.clone(), self.signal())
            .await?;
        if self.signal().is_cancelled() {
            return Err(RemoteFailure::new(
                "gateway/cancelled",
                "journal page read was cancelled",
            ));
        }
        let entries = self.ops.entries(&page);
        self.assert_page(&entries)?;
        let accepted = entries
            .iter()
            .filter(|entry| self.ops.compare(&self.ops.first(entry), &through) == Ordering::Less)
            .cloned()
            .collect::<Vec<_>>();
        if let (Some(tail), true) = (accepted.last(), !accepted.is_empty()) {
            if !self.ops.follows(&self.ops.last(tail), &through) {
                self.ops.publish(RemoteJournalChange::Prepend {
                    page: page.clone(),
                    entries: Vec::new(),
                    has_more: false,
                });
                return Err(violation(format!(
                    "{} history page is discontinuous",
                    self.ops.name()
                )));
            }
        }
        if let Some(first_entry) = accepted.first() {
            if let Ok(mut window) = self.window.lock() {
                window.first_cursor = Some(self.ops.first(first_entry));
            }
        }
        let has_more = self.ops.has_more(&page);
        self.ops.publish(RemoteJournalChange::Prepend {
            page,
            entries: accepted,
            has_more,
        });
        Ok(())
    }

    /// Record that entries before `cursor` were released by the domain.
    pub fn release_before(&self, cursor: O::Cursor) {
        if let Ok(mut window) = self.window.lock() {
            window.first_cursor = Some(cursor);
        }
    }

    /// Permanently stop follow, page requests, and the background consumer.
    pub async fn dispose(self: Arc<Self>) {
        if self.disposed.is_cancelled() {
            return;
        }
        self.disposed.cancel("journal stream disposed");
        let task = self.consumer.lock().ok().and_then(|mut slot| slot.take());
        self.lifetime.cancel("journal stream disposed");
        if let Some(task) = task {
            let _ = task.await;
        }
    }

    async fn consume(self: Arc<Self>) {
        let mut generation = 0_u64;
        let Some(mut stream) = self.stream.lock().ok().and_then(|mut slot| slot.take()) else {
            return;
        };
        loop {
            let Some(item) = stream.next().await else {
                return;
            };
            let item = match item {
                Ok(item) => item,
                Err(error) => {
                    if !self.disposed.is_cancelled() {
                        self.ops.failed(error);
                    }
                    return;
                }
            };
            if let Err(error) = self.consume_item(item, &mut generation).await {
                if !self.disposed.is_cancelled() {
                    self.ops.failed(error);
                }
                return;
            }
        }
    }

    async fn consume_item(
        &self,
        item: ItemFor<O>,
        generation: &mut u64,
    ) -> Result<(), RemoteFailure> {
        if item.generation != *generation {
            let (cursor, page) = self.opening(&item, *generation != 0)?;
            *generation = item.generation;
            item.accept();
            self.replace_from_opening(page, cursor)?;
            return Ok(());
        }
        match item.value {
            RemoteJournalFrame::Opened { .. } => Err(violation(format!(
                "{} emitted more than one opening cursor",
                self.ops.name()
            ))),
            RemoteJournalFrame::Notification { notification } => {
                self.ops
                    .publish(RemoteJournalChange::Notification { notification });
                Ok(())
            }
            RemoteJournalFrame::Entry { entry } => {
                self.accept_entry(entry, item.signal.clone()).await
            }
        }
    }

    fn opening(
        &self,
        item: &ItemFor<O>,
        resumed: bool,
    ) -> Result<(O::Cursor, O::Page), RemoteFailure> {
        let RemoteJournalFrame::Opened { cursor, page } = &item.value else {
            return Err(violation(format!(
                "{}{} emitted an entry before its opening cursor",
                if resumed { "resumed " } else { "" },
                self.ops.name(),
            )));
        };
        if resumed {
            if let Some(last) = self
                .window
                .lock()
                .ok()
                .and_then(|window| window.last_cursor.clone())
            {
                if self.ops.compare(cursor, &last) == Ordering::Less {
                    return Err(violation(format!(
                        "{} resumed at a cursor behind the last applied entry",
                        self.ops.name()
                    )));
                }
            }
        }
        Ok((cursor.clone(), page.clone()))
    }

    fn replace_from_opening(&self, page: O::Page, cursor: O::Cursor) -> Result<(), RemoteFailure> {
        self.assert_page_through(&page, &cursor)?;
        let entries = self.ops.entries(&page);
        self.assert_page(&entries)?;
        let first_cursor = entries.first().map(|entry| self.ops.first(entry));
        if let Ok(mut window) = self.window.lock() {
            window.first_cursor = first_cursor;
            window.last_cursor = Some(cursor);
        }
        let has_more = self.ops.has_more(&page);
        self.ops.publish(RemoteJournalChange::Replace {
            page,
            entries,
            has_more,
        });
        Ok(())
    }

    async fn accept_entry(
        &self,
        entry: O::Entry,
        signal: CancelToken,
    ) -> Result<(), RemoteFailure> {
        let first = self.ops.first(&entry);
        let cursor = self.ops.last(&entry);
        self.assert_entry_range(&first, &cursor)?;
        let Some(last) = self
            .window
            .lock()
            .ok()
            .and_then(|window| window.last_cursor.clone())
        else {
            return Err(violation(format!(
                "{} emitted an entry before its opening cursor",
                self.ops.name()
            )));
        };
        if self.ops.compare(&cursor, &last) != Ordering::Greater {
            return Ok(());
        }
        if self.ops.compare(&first, &last) != Ordering::Greater {
            return Err(violation(format!(
                "{} emitted a partially overlapping entry",
                self.ops.name()
            )));
        }
        if !self.ops.follows(&last, &first) {
            // `item` is superseded only by generation drift; the Rust carrier owns
            // replacement consumption. Repair reads concurrently with the physical tail
            // through the same owner and therefore uses the retained live cursor.
            let page = self
                .ops
                .read_page(
                    self.ops.repair_request(&self.initial_request),
                    cursor.clone(),
                    signal.clone(),
                )
                .await?;
            self.assert_page_through(&page, &cursor)?;
            let entries = self.ops.entries(&page);
            self.assert_page(&entries)?;
            if entries.is_empty()
                || self
                    .ops
                    .compare(&self.ops.last(entries.last().expect("nonempty")), &cursor)
                    == Ordering::Less
            {
                return Err(violation(format!(
                    "{} page did not reach its opening cursor",
                    self.ops.name()
                )));
            }
            let first_cursor = entries.first().map(|entry| self.ops.first(entry));
            if let Ok(mut window) = self.window.lock() {
                window.first_cursor = first_cursor;
                window.last_cursor = Some(cursor);
            }
            let has_more = self.ops.has_more(&page);
            self.ops.publish(RemoteJournalChange::Replace {
                page,
                entries,
                has_more,
            });
            return Ok(());
        }
        if let Ok(mut window) = self.window.lock() {
            if window.first_cursor.is_none() {
                window.first_cursor = Some(first);
            }
            window.last_cursor = Some(cursor);
        }
        self.ops.publish(RemoteJournalChange::Append { entry });
        Ok(())
    }

    fn assert_page(&self, entries: &[O::Entry]) -> Result<(), RemoteFailure> {
        let mut previous: Option<(O::Cursor, O::Cursor)> = None;
        for entry in entries {
            let first = self.ops.first(entry);
            let last = self.ops.last(entry);
            self.assert_entry_range(&first, &last)?;
            if let Some((_, previous_last)) = previous {
                if !self.ops.follows(&previous_last, &first) {
                    return Err(violation(format!(
                        "{} page contains discontinuous entries",
                        self.ops.name()
                    )));
                }
            }
            previous = Some((first, last));
        }
        Ok(())
    }

    fn assert_entry_range(&self, first: &O::Cursor, last: &O::Cursor) -> Result<(), RemoteFailure> {
        if self.ops.compare(first, last) == Ordering::Greater {
            return Err(violation(format!(
                "{} entry has an inverted cursor range",
                self.ops.name()
            )));
        }
        Ok(())
    }

    fn assert_page_through(
        &self,
        page: &O::Page,
        through: &O::Cursor,
    ) -> Result<(), RemoteFailure> {
        let entries = self.ops.entries(page);
        let tail = entries
            .last()
            .map(|entry| self.ops.last(entry))
            .unwrap_or_else(|| self.ops.empty_cursor());
        if self.ops.compare(&tail, through) != Ordering::Equal {
            return Err(violation(format!(
                "{} page did not end at its requested cursor",
                self.ops.name()
            )));
        }
        Ok(())
    }
}
