//! Process-local background-job registry.
//!
//! Rust migration of `packages/jobs/jobs-local/src/{events,index,pump,ring}.ts`.
//! The crate is intentionally platform-neutral: no UI runtime is involved in
//! this backend lane. Cordis effect binding, the real Agent registry, and the
//! durable Session service are narrow integration facades documented in
//! `registry.rs`; the job lifecycle, output ring, pump, filtering, access
//! fencing, retention, settlement, teardown, and event semantics are native
//! Rust here.

pub mod events;
pub mod pump;
pub mod registry;
pub mod ring;
pub mod types;

pub use events::{
    ControllerRegistration, EventSubscription, JobEventHub, JobEventListener, JobLayer,
    JobScopeLayers, ScopeGraph, ScopeKey, WarnSink,
};
pub use pump::{PumpHandle, PumpSink, start_pump};
pub use registry::{
    Config, JobHandle, JobOwner, JobSpec, KillResult, LocalJobRegistry, OwnerDirectory,
    SessionEventAppender, TASK_WAIT_TIMEOUT,
};
pub use ring::OutputRing;
pub use types::{
    JobAppendOptions, JobChannel, JobChunk, JobDoneFuture, JobError, JobErrorCode, JobEvent,
    JobEventFilter, JobHooks, JobId, JobKind, JobOutcome, JobOutcomeStatus, JobOutputCoordinates,
    JobOutputRead, JobOutputSource, JobRead, JobRegisteredData, JobSettleCause, JobSettledData,
    JobSourceRead, JobStatus, JobToolCall, JobView, SessionId,
};
