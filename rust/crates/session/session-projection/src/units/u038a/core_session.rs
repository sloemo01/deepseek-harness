//! Implementation of the projection session port over the core live Session
//! runtime.

use dsh_core_session::units::u023a::LiveSession;
use dsh_prelude::serde_json::Value;

use super::{ProjectionEvent, ProjectionSession};

impl ProjectionSession for LiveSession {
    fn token(&self) -> u64 {
        self.token()
    }

    fn header(&self) -> Value {
        serde_json::to_value(self.header()).expect("validated session header is JSON")
    }

    fn inherited_event_count(&self) -> u64 {
        self.inherited_event_count().get()
    }

    fn seq(&self) -> u64 {
        self.len() as u64
    }

    fn events_since(&self, from: u64) -> Vec<ProjectionEvent> {
        self.events()
            .iter()
            .skip(from as usize)
            .map(|event| ProjectionEvent {
                kind: event.kind.clone(),
                seq: event.seq.get(),
                time: event.time,
                data: event.data.clone(),
                surface_op: event.surface_op.clone(),
            })
            .collect()
    }
}
