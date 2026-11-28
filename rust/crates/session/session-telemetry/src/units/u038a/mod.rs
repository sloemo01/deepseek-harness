//! Migration unit `u038a` for `packages/session/session-telemetry`.
//!
//! This unit owns the complete capture-side seam: the backend contract and
//! record vocabulary, redaction waterfall, live/on-demand coordinator, handoff
//! cursor, lifecycle ops records, severity mapping, and failure containment.
//! Session-store and event-bus objects are represented by narrow local traits
//! because those cross-lane runtime APIs are still being migrated; the traits
//! expose only the members the TypeScript coordinator reads.

mod coordinator;
mod types;

pub use coordinator::{
    AgentErrorListener, AgentErrorReport, InMemorySessionTelemetryBus, Registration,
    SessionEventListener, SessionListener, SessionTelemetryAgent, SessionTelemetryBus,
    SessionTelemetryCapture, SessionTelemetryCaptureOptions, SessionTelemetryCoordinator,
    SessionTelemetryLogger, SessionTelemetryRecordNext, SessionTelemetryRecordRule,
    SessionTelemetryRecordWaterfall, SessionTelemetrySession, ThrownError,
    TracingSessionTelemetryLogger, install_session_telemetry,
    install_session_telemetry_with_logger,
};
pub use types::*;
