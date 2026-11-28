use super::*;
use dsh_cordis::{Context, Plugin, Runtime, Waterfall};
use dsh_core::ids::SessionId;
use dsh_prelude::async_trait;
use dsh_prelude::futures::executor::block_on;
use dsh_prelude::serde_json::json;
use std::io;
use std::sync::{Arc, Mutex};

fn boxed_error(message: &'static str) -> JobBoxedError {
    Box::new(io::Error::new(io::ErrorKind::Other, message))
}

struct NoEvents;

impl JobEvents for NoEvents {
    fn subscribe(
        &self,
        _filter: JobEventFilter,
        _listener: JobEventListener,
    ) -> JobEventUnsubscribe {
        Box::new(|| {})
    }
}

#[derive(Clone)]
struct Row {
    id: &'static str,
    label: &'static str,
    owner: Option<SessionId>,
    status: JobStatus,
}

struct ScriptedRegistry {
    rows: Mutex<Vec<Row>>,
    kills: Mutex<Vec<(JobId, Option<SessionId>, Option<String>)>>,
    refusing: Option<&'static str>,
    panicking: Option<&'static str>,
}

impl ScriptedRegistry {
    fn new(rows: Vec<Row>) -> Self {
        Self {
            rows: Mutex::new(rows),
            kills: Mutex::new(Vec::new()),
            refusing: None,
            panicking: None,
        }
    }

    fn view(row: &Row) -> JobView {
        JobView {
            id: job_id(row.id),
            kind: "bash".to_owned(),
            label: row.label.to_owned(),
            owner: row.owner.clone(),
            output_limit_bytes: None,
            status: row.status,
            progress: None,
            detail: None,
            exit_code: None,
            started_at: 0,
            finished_at: None,
            output: JobOutputState {
                total: 0,
                earliest: 0,
                spill_paths: None,
            },
        }
    }
}

#[async_trait]
impl JobRegistry for ScriptedRegistry {
    fn events(&self, _ctx: &Context) -> Arc<dyn JobEvents> {
        Arc::new(NoEvents)
    }

    fn start(&self, _spec: JobSpec) -> JobResult<JobId> {
        Err(boxed_error("not scripted"))
    }

    fn list(&self, caller: Option<&SessionId>) -> Vec<JobView> {
        self.rows
            .lock()
            .expect("rows poisoned")
            .iter()
            .filter(|row| row.owner.is_none() || row.owner.as_ref() == caller)
            .map(Self::view)
            .collect()
    }

    fn get(&self, id: &JobId, _caller: Option<&SessionId>) -> JobResult<JobView> {
        self.rows
            .lock()
            .expect("rows poisoned")
            .iter()
            .find(|row| row.id == id.as_str())
            .map(Self::view)
            .ok_or_else(|| boxed_error("unknown job"))
    }

    fn read(&self, id: &JobId, caller: Option<&SessionId>) -> JobResult<JobRead> {
        Ok(JobRead {
            chunks: Vec::new(),
            lossy: false,
            result: None,
            job: self.get(id, caller)?,
        })
    }

    fn read_at(
        &self,
        _id: &JobId,
        from: f64,
        _caller: Option<&SessionId>,
    ) -> JobResult<JobOutputRead> {
        Ok(JobOutputRead {
            chunks: Vec::new(),
            next: from as u64,
            lossy: false,
        })
    }

    fn kill(
        &self,
        id: &JobId,
        caller: Option<&SessionId>,
        reason: Option<&str>,
    ) -> JobResult<JobKillResult> {
        if self.panicking == Some(id.as_str()) {
            panic!("producer panics cancel");
        }
        if self.refusing == Some(id.as_str()) {
            return Err(boxed_error("producer refuses cancel"));
        }
        self.kills.lock().expect("kills poisoned").push((
            id.clone(),
            caller.cloned(),
            reason.map(str::to_owned),
        ));
        if let Some(row) = self
            .rows
            .lock()
            .expect("rows poisoned")
            .iter_mut()
            .find(|row| row.id == id.as_str())
        {
            row.status = JobStatus::Stopping;
        }
        Ok(JobKillResult::Requested)
    }

    async fn wait(
        &self,
        id: &JobId,
        _timeout_ms: f64,
        caller: Option<&SessionId>,
        _signal: Option<JobWaitSignal>,
    ) -> JobResult<JobView> {
        self.get(id, caller)
    }

    fn remove(&self, _id: &JobId, _caller: Option<&SessionId>) -> JobResult<()> {
        Ok(())
    }

    fn attach_controller(&self, _ctx: &Context, _name: &str) -> Box<dyn Fn() + Send + 'static> {
        Box::new(|| {})
    }
}

fn row(id: &'static str, label: &'static str, owner: Option<&str>, status: JobStatus) -> Row {
    Row {
        id,
        label,
        owner: owner.map(SessionId::from),
        status,
    }
}

#[test]
fn job_id_is_an_unvalidated_transparent_string_brand() {
    let id = job_id("not necessarily a registry id");
    assert_eq!(id.as_str(), "not necessarily a registry id");
    assert_eq!(
        dsh_prelude::serde_json::to_value(&id).unwrap(),
        json!("not necessarily a registry id")
    );
}

#[test]
fn job_error_is_a_named_harness_error_with_every_declared_code() {
    assert_eq!(
        JOB_ERROR_CODES.map(JobErrorCode::as_str),
        [
            "JOB_CONTROLLER_UNAVAILABLE",
            "JOB_NOT_FOUND",
            "JOB_FOREIGN_SESSION",
            "JOB_OWNER_NOT_LIVE",
            "JOB_OWNER_REGISTRY_UNAVAILABLE",
            "JOB_LIMIT_REACHED",
        ]
    );
    for code in JOB_ERROR_CODES {
        let error = JobError::new("job operation failed", code)
            .with_cause(io::Error::new(io::ErrorKind::Other, "registry detail"));
        assert_eq!(error.name, "JobError");
        assert_eq!(error.message(), "job operation failed");
        assert_eq!(error.code, code);
        assert_eq!(error.as_harness_error().code, code.as_str());
        assert_eq!(
            std::error::Error::source(&error)
                .map(ToString::to_string)
                .as_deref(),
            Some("registry detail")
        );
    }
}

#[test]
fn projection_and_durable_record_serialization_use_the_source_wire_shape() {
    let owner = SessionId::from("session-1");
    let view = JobView {
        id: job_id("bash-1"),
        kind: "bash".to_owned(),
        label: "sleep 60".to_owned(),
        owner: Some(owner.clone()),
        output_limit_bytes: None,
        status: JobStatus::Running,
        progress: None,
        detail: None,
        exit_code: None,
        started_at: 12,
        finished_at: None,
        output: JobOutputState {
            total: 0,
            earliest: 0,
            spill_paths: None,
        },
    };
    assert_eq!(
        dsh_prelude::serde_json::to_value(&view).unwrap(),
        json!({
            "id": "bash-1",
            "kind": "bash",
            "label": "sleep 60",
            "owner": "session-1",
            "status": "running",
            "startedAt": 12,
            "output": { "total": 0, "earliest": 0 }
        })
    );

    let settled = JobSettledData {
        registered: JobRegisteredData {
            job_id: job_id("bash-1"),
            owner,
            kind: "bash".to_owned(),
            label: "sleep 60".to_owned(),
            started_at: 12,
            tool_call: None,
        },
        finished_at: 20,
        status: JobOutcomeStatus::Completed,
        cause: JobSettleCause::Producer,
        producer_reported: true,
        detail: None,
    };
    let value = dsh_prelude::serde_json::to_value(&settled).unwrap();
    assert_eq!(value["jobId"], json!("bash-1"));
    assert_eq!(value["owner"], json!("session-1"));
    assert_eq!(value["finishedAt"], json!(20));
    assert_eq!(value["status"], json!("completed"));
    assert_eq!(value["cause"], json!("producer"));
    assert_eq!(value["producerReported"], json!(true));
    assert!(value.get("registered").is_none());
    assert!(value.get("detail").is_none());
    let decoded: JobSettledData = dsh_prelude::serde_json::from_value(value).unwrap();
    assert_eq!(decoded, settled);
}

#[test]
fn running_jobs_reports_only_owned_running_or_stopping_jobs() {
    let owner = SessionId::from("owner");
    let other = SessionId::from("other");
    let registry = ScriptedRegistry::new(vec![
        row(
            "bash-1",
            "pnpm run build",
            Some("owner"),
            JobStatus::Running,
        ),
        row("bash-2", "pnpm test", Some("owner"), JobStatus::Stopping),
        row("bash-3", "done", Some("owner"), JobStatus::Completed),
        row("bash-4", "theirs", Some("other"), JobStatus::Running),
        row("bash-5", "unowned", None, JobStatus::Running),
    ]);

    let jobs = running_jobs(&registry, &owner);
    assert_eq!(
        jobs.iter().map(|job| job.id.as_str()).collect::<Vec<_>>(),
        ["bash-1", "bash-2"]
    );
    assert!(running_jobs(&registry, &SessionId::from("nobody")).is_empty());
    let _ = other;
}

#[test]
fn archive_activity_prepends_the_job_family_to_the_rest_of_the_waterfall() {
    let owner = SessionId::from("owner");
    let registry = ScriptedRegistry::new(vec![row(
        "bash-1",
        "pnpm run build",
        Some("owner"),
        JobStatus::Running,
    )]);
    let rest = vec![SessionActivity {
        kind: "turn".to_owned(),
        items: None,
    }];

    let answer = block_on(answer_session_activity(&registry, &owner, async {
        rest.clone()
    }));
    assert_eq!(
        answer,
        vec![
            SessionActivity {
                kind: "job".to_owned(),
                items: Some(vec![SessionActivityItem {
                    id: "bash-1".to_owned(),
                    label: Some("pnpm run build".to_owned()),
                }]),
            },
            SessionActivity {
                kind: "turn".to_owned(),
                items: None,
            },
        ]
    );
}

#[test]
fn archive_stop_uses_the_exact_reason_and_continues_after_a_refusing_producer() {
    let owner = SessionId::from("owner");
    let mut registry = ScriptedRegistry::new(vec![
        row("bash-1", "stubborn", Some("owner"), JobStatus::Running),
        row("bash-2", "quiet", Some("owner"), JobStatus::Running),
        row("bash-3", "theirs", Some("other"), JobStatus::Running),
    ]);
    registry.refusing = Some("bash-1");
    let mut warnings = Vec::new();

    stop_archived_session_jobs(&registry, &owner, |message| warnings.push(message));

    let kills = registry.kills.lock().expect("kills poisoned");
    assert_eq!(kills.len(), 1);
    assert_eq!(kills[0].0.as_str(), "bash-2");
    assert_eq!(kills[0].1, Some(owner.clone()));
    assert_eq!(kills[0].2.as_deref(), Some("session archived"));
    drop(kills);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("killing \"bash-1\""));
    assert!(warnings[0].ends_with("failed: Error: producer refuses cancel"));

    // A second stop finds the survivor already stopping and asks it again.
    stop_archived_session_jobs(&registry, &owner, |_| {});
    assert_eq!(registry.kills.lock().expect("kills poisoned").len(), 2);
}

#[test]
fn archive_stop_contains_a_panicking_cancel_and_still_reaches_later_jobs() {
    let owner = SessionId::from("owner");
    let mut registry = ScriptedRegistry::new(vec![
        row("bash-1", "panics", Some("owner"), JobStatus::Running),
        row("bash-2", "quiet", Some("owner"), JobStatus::Running),
    ]);
    registry.panicking = Some("bash-1");
    let mut warnings = Vec::new();

    stop_archived_session_jobs(&registry, &owner, |message| warnings.push(message));

    assert_eq!(registry.kills.lock().expect("kills poisoned").len(), 1);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].ends_with("failed: Error: producer panics cancel"));
}

#[test]
fn events_filters_kind_map_and_kill_result_keep_the_source_wire_vocabulary() {
    assert_eq!(JobKindMap::default().bash, "bash");
    assert_eq!(SESSION_EVENT_JOB_REGISTERED, "job/registered");
    assert_eq!(SESSION_EVENT_JOB_SETTLED, "job/settled");
    assert_eq!(
        dsh_prelude::serde_json::to_value(JobKillResult::AlreadyFinished).unwrap(),
        json!("already-finished")
    );
    assert_eq!(
        dsh_prelude::serde_json::to_value(JobEventFilter::Owner {
            owner: SessionId::from("session-1"),
        })
        .unwrap(),
        json!({ "owner": "session-1" })
    );
    assert_eq!(
        dsh_prelude::serde_json::to_value(JobEventFilter::Owners {
            owners: JobEventOwners::Scope,
        })
        .unwrap(),
        json!({ "owners": "scope" })
    );

    let output = JobEvent::Output {
        id: job_id("bash-1"),
        owner: None,
        total: 42,
    };
    assert_eq!(
        dsh_prelude::serde_json::to_value(output).unwrap(),
        json!({ "type": "output", "id": "bash-1", "total": 42 })
    );
}

#[test]
fn concrete_registry_mounts_as_the_single_jobs_service() {
    block_on(async {
        let registry = Arc::new(ScriptedRegistry::new(Vec::new()));
        let first = JobRegistryPlugin::new(registry.clone());
        let second = JobRegistryPlugin::new(registry);
        let mut runtime = Runtime::new();
        runtime.mount(&first).await.unwrap();

        let service = runtime
            .get::<JobService>(JOB_SERVICE_NAME)
            .expect("jobs service is registered");
        let caller = SessionId::from("session-1");
        assert!(service.list(Some(&caller)).is_empty());
        drop(service);

        let duplicate = runtime.mount(&second).await.unwrap_err();
        assert!(format!("{duplicate:#}").contains("service jobs already has a provider"));

        runtime.shutdown().await;
    });
}

#[derive(Default)]
struct StopEvents {
    listeners: Arc<Mutex<Vec<SessionStopListener>>>,
}

impl StopEvents {
    fn dispatch(&self, input: &SessionActivityRequest) {
        for listener in self
            .listeners
            .lock()
            .expect("stop listeners poisoned")
            .iter()
        {
            listener(input);
        }
    }
}

impl SessionStopEvents for StopEvents {
    fn on_session_stop(
        &self,
        ctx: &Context,
        listener: SessionStopListener,
    ) -> Result<(), dsh_cordis::ContextError> {
        self.listeners
            .lock()
            .expect("stop listeners poisoned")
            .push(listener.clone());
        let listeners = self.listeners.clone();
        ctx.effect(move || async move {
            listeners
                .lock()
                .expect("stop listeners poisoned")
                .retain(|entry| !Arc::ptr_eq(entry, &listener));
        })?;
        Ok(())
    }
}

struct AdmissionPlugin {
    activity: Waterfall<SessionActivityRequest, Vec<SessionActivity>>,
    stop: StopEvents,
    registry: Arc<ScriptedRegistry>,
}

#[async_trait]
impl Plugin for AdmissionPlugin {
    fn name(&self) -> &'static str {
        "job-archive-admission-test"
    }

    async fn apply(&self, ctx: &dsh_cordis::Context) -> dsh_prelude::anyhow::Result<()> {
        install_job_archive_admission(ctx, &self.activity, &self.stop, self.registry.clone())?;
        Ok(())
    }
}

#[test]
fn installed_activity_listener_is_effect_scoped() {
    block_on(async {
        let owner = SessionId::from("owner");
        let plugin = AdmissionPlugin {
            activity: Waterfall::new(),
            stop: StopEvents::default(),
            registry: Arc::new(ScriptedRegistry::new(vec![row(
                "bash-1",
                "pnpm run build",
                Some("owner"),
                JobStatus::Running,
            )])),
        };
        let mut runtime = Runtime::new();
        runtime.mount(&plugin).await.unwrap();
        let request = SessionActivityRequest {
            session_id: owner.clone(),
        };
        let answer = plugin
            .activity
            .dispatch(&request, || Box::pin(async { Vec::new() }))
            .await;
        assert_eq!(answer.len(), 1);
        assert_eq!(answer[0].kind, "job");
        plugin.stop.dispatch(&request);
        assert_eq!(
            plugin.registry.kills.lock().expect("kills poisoned").len(),
            1
        );

        runtime.shutdown().await;
        plugin.stop.dispatch(&request);
        assert_eq!(
            plugin.registry.kills.lock().expect("kills poisoned").len(),
            1
        );
        let answer = plugin
            .activity
            .dispatch(&request, || Box::pin(async { Vec::new() }))
            .await;
        assert!(answer.is_empty());
    });
}
