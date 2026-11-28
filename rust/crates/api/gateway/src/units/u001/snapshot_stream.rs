//! Baseline-and-delta protocol layered over a reconnecting Remote stream.

use crate::units::u001::error::RemoteFailure;
use crate::units::u001::remote_stream::{RemoteStream, RemoteStreamControl};
use futures::StreamExt;
use std::fmt;
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;

/// Domain value split into an opening snapshot or incremental delta.
pub enum SnapshotOrDelta<Snapshot, Delta> {
    /// Complete replacement baseline.
    Snapshot(Snapshot),
    /// Incremental update.
    Delta(Delta),
}

/// Discriminator implemented by domain frame enums.
pub trait SnapshotFrame: Sized {
    /// Complete snapshot type.
    type Snapshot;
    /// Incremental delta type.
    type Delta;
    /// Distinguish the opening snapshot from later deltas.
    fn split(self) -> SnapshotOrDelta<Self::Snapshot, Self::Delta>;
}

/// Domain publication callbacks for one snapshot stream.
pub struct RemoteSnapshotStreamOptions<S, D> {
    /// Diagnostic stream name used in protocol failures.
    pub name: String,
    /// Atomically replace the domain model from a complete snapshot.
    pub replace: Arc<dyn Fn(S) -> Result<(), RemoteFailure> + Send + Sync>,
    /// Apply one incremental update after the generation snapshot.
    pub update: Arc<dyn Fn(D) -> Result<(), RemoteFailure> + Send + Sync>,
    /// Publish a terminal business or protocol failure.
    pub failed: Arc<dyn Fn(RemoteFailure) + Send + Sync>,
}

impl<S, D> fmt::Debug for RemoteSnapshotStreamOptions<S, D> {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("RemoteSnapshotStreamOptions")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

fn protocol_violation(message: String) -> RemoteFailure {
    RemoteFailure::new("gateway/internal", message)
}

/// Consumes generations that each contain exactly one opening snapshot followed
/// by deltas. The previous snapshot remains published while the underlying
/// stream retries.
pub struct RemoteSnapshotStream<F>
where
    F: SnapshotFrame + Send + 'static,
    F::Snapshot: Send + 'static,
    F::Delta: Send + 'static,
{
    stream: Option<RemoteStream<F>>,
    control: RemoteStreamControl,
    options: Arc<RemoteSnapshotStreamOptions<F::Snapshot, F::Delta>>,
    state: Arc<Mutex<SnapshotState>>,
}

struct SnapshotState {
    started: bool,
    disposed: bool,
    done: Option<JoinHandle<()>>,
}

impl<F> fmt::Debug for RemoteSnapshotStream<F>
where
    F: SnapshotFrame + Send + 'static,
    F::Snapshot: Send + 'static,
    F::Delta: Send + 'static,
{
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("RemoteSnapshotStream")
            .finish_non_exhaustive()
    }
}

impl<F> RemoteSnapshotStream<F>
where
    F: SnapshotFrame + Send + 'static,
    F::Snapshot: Send + 'static,
    F::Delta: Send + 'static,
{
    /// Construct a consumer over a reconnecting physical-generation stream.
    pub fn new(
        stream: RemoteStream<F>,
        options: RemoteSnapshotStreamOptions<F::Snapshot, F::Delta>,
    ) -> Self {
        let control = stream.control();
        Self {
            stream: Some(stream),
            control,
            options: Arc::new(options),
            state: Arc::new(Mutex::new(SnapshotState {
                started: false,
                disposed: false,
                done: None,
            })),
        }
    }

    /// Start the single consumer; repeated calls are inert.
    pub fn start(&mut self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.started {
            return;
        }
        state.started = true;
        let Some(stream) = self.stream.take() else {
            return;
        };
        state.done = Some(tokio::spawn(consume(
            stream,
            Arc::clone(&self.options),
            Arc::clone(&self.state),
        )));
    }

    /// Replace the active physical generation without discarding the published snapshot.
    pub fn restart(&self) {
        self.control.restart();
    }

    /// Permanently stop the stream and wait for its consumer to become quiescent.
    pub async fn dispose(mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.disposed = true;
        }
        self.control.cancel();
        if let Some(stream) = self.stream.take() {
            stream.dispose().await;
        }
        let done = self
            .state
            .lock()
            .ok()
            .and_then(|mut state| state.done.take());
        if let Some(done) = done {
            let _ = done.await;
        }
    }
}

async fn consume<F>(
    mut stream: RemoteStream<F>,
    options: Arc<RemoteSnapshotStreamOptions<F::Snapshot, F::Delta>>,
    state: Arc<Mutex<SnapshotState>>,
) where
    F: SnapshotFrame + Send + 'static,
    F::Snapshot: Send + 'static,
    F::Delta: Send + 'static,
{
    let mut generation = 0_u64;
    let mut snapshot_seen = false;
    while let Some(item) = stream.next().await {
        let outcome: Result<(), RemoteFailure> = (|| {
            let item = item?;
            if item.generation != generation {
                generation = item.generation;
                snapshot_seen = false;
            }
            let accept = item.acceptor();
            match item.value.split() {
                SnapshotOrDelta::Snapshot(snapshot) => {
                    if snapshot_seen {
                        return Err(protocol_violation(format!(
                            "{} emitted more than one opening snapshot",
                            options.name
                        )));
                    }
                    (options.replace)(snapshot)?;
                    snapshot_seen = true;
                    accept();
                    Ok(())
                }
                SnapshotOrDelta::Delta(delta) => {
                    if !snapshot_seen {
                        return Err(protocol_violation(format!(
                            "{} emitted an update before its opening snapshot",
                            options.name
                        )));
                    }
                    (options.update)(delta)
                }
            }
        })();
        if let Err(error) = outcome {
            let disposed = state.lock().map(|state| state.disposed).unwrap_or(true);
            if !disposed {
                (options.failed)(error);
            }
            return;
        }
    }
}
