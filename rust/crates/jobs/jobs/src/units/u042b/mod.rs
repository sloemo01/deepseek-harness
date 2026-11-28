//! Background-job service seam (`ctx.jobs`).
//!
//! This unit ports the registry contract, producer/runtime vocabulary,
//! client-safe projections, coded errors, job identity brand, and workspace
//! archive-admission behavior from `packages/jobs/jobs`.

mod archive_admission;
mod brand;
mod error;
mod types;
mod view;

pub use archive_admission::{
    JobArchiveActivityListener, JobArchiveAdmission, SessionActivity, SessionActivityItem,
    SessionActivityRequest, SessionStopEvents, SessionStopListener, answer_session_activity,
    install_job_archive_admission, job_session_activity, running_jobs, stop_archived_session_jobs,
};
pub use brand::{JobId, job_id};
pub use error::{JOB_ERROR_CODES, JobError, JobErrorCode};
pub use types::{
    JOB_SERVICE_NAME, JobAppendOptions, JobBoxedError, JobCancel, JobDoneFuture, JobEvent,
    JobEventFilter, JobEventListener, JobEventOwners, JobEventUnsubscribe, JobEvents, JobHandle,
    JobHooks, JobKillResult, JobOutcome, JobOutcomeStatus, JobOutputRead, JobOutputSource, JobRead,
    JobRegisteredData, JobRegistry, JobRegistryPlugin, JobResult, JobService, JobSettleCause,
    JobSettledData, JobSourceRead, JobSpec, JobStarter, JobToolCall, JobWaitSignal,
    JobWaitSignalSource, SESSION_EVENT_JOB_REGISTERED, SESSION_EVENT_JOB_SETTLED,
};
pub use view::{
    JOB_KIND_BASH, JobChannel, JobChunk, JobKind, JobKindMap, JobOutputState, JobStatus, JobView,
};

#[cfg(test)]
mod tests;
