//! Workspace archive admission contributed by the job registry seam.
//!
//! Ported from `packages/jobs/jobs/src/archive-admission.ts`.

use crate::units::u042b::{JobBoxedError, JobError, JobRegistry, JobView};
use dsh_cordis::{BoxFuture, Context, ContextError, Next, Waterfall, WaterfallListener};
use dsh_core::ids::SessionId;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tracing;
use dsh_util_error::HarnessError;
use std::any::Any;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

/// One active item of a workspace archive-admission family.
///
/// This is the minimal compatible projection of the workspace package's
/// `SessionActivityItem`; the owning workspace crate will eventually provide
/// the shared type during integration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SessionActivityItem {
    /// Family-specific identity.
    pub id: String,
    /// Display label when the family carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// One reason a session counts as active for archive admission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SessionActivity {
    /// Activity family key. The job seam contributes exactly `job`.
    pub kind: String,
    /// Active items of the family.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<SessionActivityItem>>,
}

/// Input of the workspace `session-activity` waterfall.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SessionActivityRequest {
    /// Session being considered for archival.
    #[serde(rename = "sessionId")]
    pub session_id: SessionId,
}

/// The jobs the Session owns that have not settled.
///
/// Unowned jobs in the same listing belong to nobody. This preserves the exact
/// ordering returned by the registry's registration-ordered `list`.
pub fn running_jobs<R>(registry: &R, owner: &SessionId) -> Vec<JobView>
where
    R: JobRegistry + ?Sized,
{
    registry
        .list(Some(owner))
        .into_iter()
        .filter(|job| job.owner.as_ref() == Some(owner) && job.status.is_live())
        .collect()
}

/// Build the job family admitted for an archive check, or `None` when no owned
/// running or stopping job exists.
pub fn job_session_activity(jobs: Vec<JobView>) -> Option<SessionActivity> {
    if jobs.is_empty() {
        return None;
    }
    Some(SessionActivity {
        kind: "job".to_owned(),
        items: Some(
            jobs.into_iter()
                .map(|job| SessionActivityItem {
                    id: job.id.into_inner(),
                    label: Some(job.label),
                })
                .collect(),
        ),
    })
}

/// Answer the workspace activity waterfall: compute this seam's jobs before
/// awaiting the rest of the chain, then prepend the nonempty `job` family.
pub async fn answer_session_activity<R>(
    registry: &R,
    owner: &SessionId,
    rest: impl Future<Output = Vec<SessionActivity>>,
) -> Vec<SessionActivity>
where
    R: JobRegistry + ?Sized,
{
    let jobs = running_jobs(registry, owner);
    let rest = rest.await;
    match job_session_activity(jobs) {
        None => rest,
        Some(own) => {
            let mut answer = Vec::with_capacity(rest.len() + 1);
            answer.push(own);
            answer.extend(rest);
            answer
        }
    }
}

/// Render an error the way JavaScript's `String(error)` renders an Error object.
fn javascript_error_string(error: &JobBoxedError) -> String {
    if let Some(job_error) = error.downcast_ref::<JobError>() {
        return format!("{}: {}", job_error.name, job_error.message());
    }
    if let Some(harness_error) = error.downcast_ref::<HarnessError>() {
        return format!("{}: {}", harness_error.name, harness_error.message());
    }
    format!("Error: {error}")
}

fn panic_payload_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "panic".to_owned()
    }
}

/// Kill every owned live job for an archived Session.
///
/// A producer throwing on cancel is reported through `warn` and does not keep
/// the Session's other jobs running. The reason is verbatim `session archived`.
pub fn stop_archived_session_jobs<R>(registry: &R, owner: &SessionId, mut warn: impl FnMut(String))
where
    R: JobRegistry + ?Sized,
{
    for job in running_jobs(registry, owner) {
        let kill = catch_unwind(AssertUnwindSafe(|| {
            registry.kill(&job.id, Some(owner), Some("session archived"))
        }));
        let failure = match kill {
            Ok(Ok(_)) => None,
            Ok(Err(error)) => Some(javascript_error_string(&error)),
            Err(payload) => Some(format!(
                "Error: {}",
                panic_payload_message(payload.as_ref())
            )),
        };
        if let Some(failure) = failure {
            warn(format!(
                "jobs: killing \"{}\" for an archived Session failed: {failure}",
                job.id
            ));
        }
    }
}

/// Listener registered for the workspace parallel `session-stop` event.
pub type SessionStopListener = Arc<dyn Fn(&SessionActivityRequest) + Send + Sync + 'static>;

/// Registration surface of the workspace parallel `session-stop` event.
///
/// The workspace/cordis integration owns dispatch. Implementations must invoke
/// every registered listener for each stop request and keep registration scoped
/// to the supplied activation context, matching the TypeScript parallel event.
pub trait SessionStopEvents: Send + Sync {
    /// Register one effect-scoped stop listener.
    fn on_session_stop(
        &self,
        ctx: &Context,
        listener: SessionStopListener,
    ) -> Result<(), ContextError>;
}

/// Waterfall listener form of the archive-activity answer.
pub struct JobArchiveActivityListener<R: JobRegistry + ?Sized> {
    registry: Arc<R>,
}

impl<R: JobRegistry + ?Sized> JobArchiveActivityListener<R> {
    pub fn new(registry: Arc<R>) -> Self {
        Self { registry }
    }
}

impl<R> WaterfallListener<SessionActivityRequest, Vec<SessionActivity>>
    for JobArchiveActivityListener<R>
where
    R: JobRegistry + ?Sized + 'static,
{
    fn call<'a>(
        &'a self,
        input: &'a SessionActivityRequest,
        next: Next<'a, Vec<SessionActivity>>,
    ) -> BoxFuture<'a, Vec<SessionActivity>> {
        // TypeScript async listeners execute up to their first await eagerly;
        // computing the listing here preserves that ordering relative to next().
        let jobs = running_jobs(self.registry.as_ref(), &input.session_id);
        Box::pin(async move {
            let rest = next.run().await;
            match job_session_activity(jobs) {
                None => rest,
                Some(own) => {
                    let mut answer = Vec::with_capacity(rest.len() + 1);
                    answer.push(own);
                    answer.extend(rest);
                    answer
                }
            }
        })
    }
}

/// Effect handle created by [`install_job_archive_admission`]. It owns no extra
/// state beyond the registry; the activity listener is removed by the passed
/// activation context, while `session_stopped` is the stop-half behavior ready
/// for the workspace parallel-event hook.
pub struct JobArchiveAdmission<R: JobRegistry + ?Sized> {
    registry: Arc<R>,
}

impl<R> JobArchiveAdmission<R>
where
    R: JobRegistry + ?Sized,
{
    /// Kill this session's owned live jobs with the archive reason.
    pub fn session_stopped(&self, session_id: &SessionId) {
        stop_archived_session_jobs(self.registry.as_ref(), session_id, |message| {
            tracing::warn!("{}", message);
        });
    }

    /// Kill this session's owned live jobs, reporting through the supplied logger.
    pub fn session_stopped_with_logger(&self, session_id: &SessionId, warn: impl FnMut(String)) {
        stop_archived_session_jobs(self.registry.as_ref(), session_id, warn);
    }
}

/// Install both job archive-admission listeners as effects on `ctx`.
///
/// `activity` is the workspace waterfall and `stop` its parallel stop event.
/// The current Rust workspace/cordis integration does not yet provide the stop
/// bus implementation; once supplied, this function wires the complete source
/// behavior with the same registration order as TypeScript.
pub fn install_job_archive_admission<R>(
    ctx: &Context,
    activity: &Waterfall<SessionActivityRequest, Vec<SessionActivity>>,
    stop: &dyn SessionStopEvents,
    registry: Arc<R>,
) -> Result<JobArchiveAdmission<R>, ContextError>
where
    R: JobRegistry + ?Sized + 'static,
{
    activity.on(
        ctx,
        false,
        JobArchiveActivityListener::new(registry.clone()),
    )?;
    let stop_registry = registry.clone();
    stop.on_session_stop(
        ctx,
        Arc::new(move |input: &SessionActivityRequest| {
            stop_archived_session_jobs(stop_registry.as_ref(), &input.session_id, |message| {
                tracing::warn!("{}", message);
            });
        }),
    )?;
    Ok(JobArchiveAdmission { registry })
}
