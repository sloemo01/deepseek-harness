//! Port of the three tool executors in `index.ts`: `job_output` (including
//! its bounded wait and user-steer release), `job_list`, and `job_kill`.
//! Registry and agent facts arrive through narrow async facades the
//! integration layer implements over the real services.

use std::sync::Arc;

use dsh_prelude::async_trait;

use super::controller::ToolJobsController;
use super::notice::read_body;
use super::render::{PublicJobSnapshot, public_job};
use super::schema::{
    KillOutcome, RELEASED_BY_USER_STEERED, ToolArgsError, merge_released_detail, validate_job_id,
    validate_timeout_ms,
};
use super::{JobRead, JobView, ResolvedConfig};

/// Narrow facade over `ctx.jobs` for the surfaces the tools consume.
#[async_trait]
pub trait JobsFacade: Send + Sync {
    /// `jobs.read(id, caller)`: the consuming read.
    async fn read(&self, id: &str, caller: Option<&str>) -> Result<JobRead, String>;
    /// `jobs.get(id, caller)`: current projection without consuming output.
    async fn get(&self, id: &str, caller: Option<&str>) -> Result<JobView, String>;
    /// `jobs.list(caller)`: owner-visible jobs.
    async fn list(&self, caller: Option<&str>) -> Vec<JobView>;
    /// `jobs.kill(id, caller, reason)`: `requested` for live work, otherwise `already-finished`.
    async fn kill(&self, id: &str, caller: Option<&str>, reason: Option<&str>) -> KillResult;
    /// `jobs.wait(id, timeoutMs, caller)`: resolves at settlement or timeout;
    /// errors on caller cancellation (the abort signal is integration-owned).
    async fn wait(
        &self,
        id: &str,
        timeout_ms: f64,
        caller: Option<&str>,
    ) -> Result<JobView, String>;
}

/// Kill outcomes as the registry reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillResult {
    Requested,
    AlreadyFinished,
}

/// Shared controller state the executors mutate through the tool pipeline.
pub type SharedController = Arc<std::sync::Mutex<ToolJobsController>>;

/// The parsed arguments of one `job_output` call.
#[derive(Debug, Clone, PartialEq)]
pub struct JobOutputArgs {
    pub job_id: String,
    pub wait: bool,
    pub timeout_ms: Option<f64>,
}

/// Parse and validate `job_output` arguments exactly as its execute does.
pub fn parse_job_output_args(
    args: &dsh_prelude::serde_json::Value,
) -> Result<JobOutputArgs, ToolArgsError> {
    let job_id = args.get("job_id").and_then(|v| v.as_str()).unwrap_or("");
    let id = validate_job_id(job_id)?;
    let timeout_ms = args.get("timeout_ms").and_then(|v| v.as_f64());
    validate_timeout_ms(timeout_ms)?;
    Ok(JobOutputArgs {
        job_id: id,
        wait: args.get("wait").and_then(|v| v.as_bool()).unwrap_or(false),
        timeout_ms,
    })
}

/// The `job_output` result value, pre-render: `{ text, job }`.
#[derive(Debug, Clone, PartialEq)]
pub struct JobOutputValue {
    pub text: String,
    pub job: PublicJobSnapshot,
}

/// Outcome of the wait phase: how a released wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitRelease {
    /// The wait settled or timed out on its own.
    Uninterrupted,
    /// User-authored next-step input released the wait.
    UserSteered,
}

/// Clamp one model-supplied or default timeout to the configured cap.
pub fn clamp_timeout(config: &ResolvedConfig, timeout_ms: Option<f64>) -> f64 {
    timeout_ms
        .unwrap_or(config.wait_timeout_ms)
        .min(config.max_wait_timeout_ms)
}

/// `job_output`'s read-and-assemble path after any wait has ended.
///
/// Mirrors the post-wait body of execute: the consuming read, the released
/// wait's settlement commit, withdrawal of a still-pending notice (whose
/// `held` text the result prepends), and the user-steer detail merge.
/// Returns the value plus the inbox-withdrawal fact `(owner, message_id)`
/// integration uses to remove the notice message.
pub fn assemble_job_output_read(
    controller: &mut ToolJobsController,
    read: &JobRead,
    released_by: Option<&str>,
) -> (JobOutputValue, Option<(String, String)>) {
    let (mut text, mut job) = read_body(read);
    // This result carries any settlement the released wait suppressed.
    if released_by.is_some() {
        controller.commit_released_read(&read.job.id);
    }
    let mut withdrawal = None;
    if let Some(notice) = controller.withdraw_notice(&read.job.id) {
        // This result covers everything the pending notice reports.
        withdrawal = Some((notice.owner.clone(), notice.message_id.clone()));
        text = format!("{}{}", notice.held.unwrap_or_default(), text);
    }
    if let Some(released_by) = released_by {
        merge_released_detail(&mut job, released_by);
    }
    (JobOutputValue { text, job }, withdrawal)
}

/// `job_list` execute: the owner-visible projections, no output cursor or
/// completion notice consumed.
pub async fn execute_job_list(
    jobs: &dyn JobsFacade,
    caller: Option<&str>,
) -> Vec<PublicJobSnapshot> {
    jobs.list(caller).await.iter().map(public_job).collect()
}

/// The `job_kill` result value: `{ outcome, job }`.
#[derive(Debug, Clone, PartialEq)]
pub struct JobKillValue {
    pub outcome: KillOutcome,
    pub job: PublicJobSnapshot,
}

/// Parse and validate `job_kill` arguments.
pub fn parse_job_kill_args(
    args: &dsh_prelude::serde_json::Value,
) -> Result<(String, Option<String>), ToolArgsError> {
    let job_id = args.get("job_id").and_then(|v| v.as_str()).unwrap_or("");
    let id = validate_job_id(job_id)?;
    let reason = args
        .get("reason")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    Ok((id, reason))
}

/// `job_kill` execute: request cancellation, record the model's own kill so
/// its settlement notice is not repeated, and project current state without
/// consuming pending output.
pub async fn execute_job_kill(
    jobs: &dyn JobsFacade,
    controller: &mut ToolJobsController,
    args: &dsh_prelude::serde_json::Value,
    caller: Option<&str>,
) -> Result<JobKillValue, ToolArgsError> {
    let (id, reason) = parse_job_kill_args(args)?;
    let result = jobs.kill(&id, caller, reason.as_deref()).await;
    // The model's own kill is its delivery: the settlement notice would only
    // repeat what this tool result already said.
    if result == KillResult::Requested {
        controller.record_model_kill(&id);
    }
    // A projection describes current state without consuming pending output.
    let job = jobs
        .get(&id, caller)
        .await
        .map_err(|message| ToolArgsError(vec![message]))?;
    Ok(JobKillValue {
        outcome: match result {
            KillResult::AlreadyFinished => KillOutcome::AlreadyFinished,
            KillResult::Requested => KillOutcome::CancellationRequested,
        },
        job: public_job(&job),
    })
}

/// The wait phase of `job_output`, factored from execute: run the bounded
/// wait, releasing early when `user_steered` becomes true (the integration
/// layer polls or is notified of `agent/inbox/inserted` and passes the
/// user-authored-input fact). Returns how the wait ended; a caller-side
/// abort surfaces as the error string the tool pipeline maps to its
/// cancellation path.
///
/// The user-steer release mirrors the TypeScript control flow: when input
/// releases the wait, the plugin claims the read that follows it so a
/// settlement landing first is delivered by the result, not a notice.
pub async fn run_job_output_wait(
    jobs: &dyn JobsFacade,
    controller: &SharedController,
    id: &str,
    timeout_ms: f64,
    caller: Option<&str>,
    mut user_steered: impl FnMut() -> bool + Send,
) -> Result<WaitRelease, String> {
    use dsh_prelude::tokio;
    // Poll the steer fact alongside the wait; the registry's own timeout is
    // the deadline, matching `jobs.wait` rejecting only for caller abort.
    let wait = jobs.wait(id, timeout_ms, caller);
    tokio::pin!(wait);
    let released = loop {
        if user_steered() {
            break true;
        }
        match tokio::time::timeout(std::time::Duration::from_millis(25), &mut wait).await {
            Ok(result) => {
                result?;
                break false;
            }
            Err(_) => continue,
        }
    };
    if released {
        controller.lock().unwrap().begin_released_read(id);
        return Ok(WaitRelease::UserSteered);
    }
    Ok(WaitRelease::Uninterrupted)
}

/// Complete `job_output` execute for the non-async assembly: given the wait
/// outcome and the read, produce the value. The `end_released_read` claim
/// close runs in the same call, mirroring the `finally` of the TypeScript
/// execute; a suppressed settlement surfacing here is returned so
/// integration delivers it.
pub fn finish_job_output(
    controller: &mut ToolJobsController,
    read: &JobRead,
    wait_release: WaitRelease,
) -> (
    JobOutputValue,
    Option<(String, String)>,
    Option<super::SettledEvent>,
) {
    let released_by = match wait_release {
        WaitRelease::UserSteered => Some(RELEASED_BY_USER_STEERED),
        WaitRelease::Uninterrupted => None,
    };
    let (value, withdrawal) = assemble_job_output_read(controller, read, released_by);
    let suppressed = if wait_release == WaitRelease::UserSteered {
        controller.end_released_read(&read.job.id)
    } else {
        None
    };
    (value, withdrawal, suppressed)
}
