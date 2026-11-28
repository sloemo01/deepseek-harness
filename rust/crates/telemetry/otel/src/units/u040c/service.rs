//! Shared transport provider entry point mirroring the Cordis `OTel` service.
//!
//! Rust migration of `packages/telemetry/otel/src/index.ts`. The TypeScript class is a Cordis
//! `Service`; the Rust port keeps the same factory surface as a plain struct because the
//! dependency-injection container is a cross-lane integration concern. Mounting the service
//! creates no queue, identity, or network connection — channels own all of those.

use crate::units::u040c::event_log::{EventLogOptions, EventLogReporter};
use crate::units::u040c::session_log::{
    SessionLogConfigError, SessionLogOptions, SessionLogReporter,
};

/// Shared transport provider. Mounting creates no queue, identity, or network connection.
#[derive(Debug, Default)]
pub struct OTel {
    _private: (),
}

impl OTel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Create an independent ordinary-event channel with count-based batching
    /// (`createEventReporter`). The injected consumer must drain it during its fiber disposal.
    /// The returned channel shares no state with other channels.
    pub fn create_event_reporter(&self, options: EventLogOptions) -> EventLogReporter {
        EventLogReporter::new(options)
    }

    /// Create an independent byte-bounded Session-log channel (`createSessionLogReporter`).
    /// Authorization and redaction precede reporting; the consumer owns shutdown and its
    /// outer deadline. Validation failures are loud, matching the TypeScript constructor.
    pub fn create_session_log_reporter(
        &self,
        options: SessionLogOptions,
    ) -> Result<SessionLogReporter, SessionLogConfigError> {
        SessionLogReporter::new(options)
    }
}
