//! Live Host-wide Session projection control stream with reconnect baselines.

use crate::units::u002::wire::{
    ProjectionChange, SessionControlBaseline, SessionControlFrame, SessionId,
    SessionProjectionBaseline,
};
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// One attached Session's exact projection snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionProjectionSnapshot {
    pub session_id: SessionId,
    pub as_of_seq: i64,
    pub values: BTreeMap<String, Value>,
}

/// Narrow projection-registry seam used by the control controller.
///
/// Integration point: the Session Projection Rust unit supplies snapshots in
/// registration order after validating every value. This controller only
/// republishes complete values; it never folds domain state locally.
pub trait ControlProjectionSource: Send + Sync {
    fn projection_snapshots(&self) -> Vec<SessionProjectionSnapshot>;
}

/// Owns the Host-wide Session control stream.
pub struct SessionControlController {
    source: Arc<dyn ControlProjectionSource>,
    streams: Arc<Mutex<Vec<UnboundedSender<SessionControlFrame>>>>,
}

impl SessionControlController {
    /// Create a controller over the projection source.
    pub fn new(source: Arc<dyn ControlProjectionSource>) -> Self {
        Self {
            source,
            streams: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Open one generation of Host-wide live control state. The first item is
    /// always exactly one complete baseline.
    pub fn control(&self) -> UnboundedReceiver<SessionControlFrame> {
        let (sender, receiver) = mpsc::unbounded_channel();
        self.streams
            .lock()
            .expect("control streams poisoned")
            .push(sender.clone());
        let _ = sender.send(SessionControlFrame::Baseline {
            value: self.baseline(),
        });
        receiver
    }

    /// Publish one projection update to every open stream. Slow-consumer
    /// backpressure is intentionally unbounded like the oracle's in-process
    /// queue; terminal stream failure removes that stream on the next send.
    pub fn broadcast_projection(
        &self,
        session_id: SessionId,
        seq: i64,
        changes: Vec<ProjectionChange>,
    ) {
        self.broadcast(SessionControlFrame::Projection {
            session_id,
            seq,
            changes,
        });
    }

    /// End every stream; new baselines can still be opened afterwards.
    pub fn close_streams(&self) {
        self.streams
            .lock()
            .expect("control streams poisoned")
            .clear();
    }

    /// Number of currently registered streams, exposed for lifecycle tests and
    /// integration diagnostics.
    pub fn stream_count(&self) -> usize {
        self.streams.lock().expect("control streams poisoned").len()
    }

    fn baseline(&self) -> SessionControlBaseline {
        let projections = self
            .source
            .projection_snapshots()
            .into_iter()
            .map(|snapshot| {
                (
                    snapshot.session_id,
                    SessionProjectionBaseline {
                        as_of_seq: snapshot.as_of_seq,
                        values: snapshot.values,
                    },
                )
            })
            .collect();
        SessionControlBaseline { projections }
    }

    fn broadcast(&self, frame: SessionControlFrame) {
        let mut streams = self.streams.lock().expect("control streams poisoned");
        streams.retain(|stream| stream.send(frame.clone()).is_ok());
    }
}
