//! Behavioral fixtures ported from `packages/jobs/tool-jobs/tests/tool-jobs.spec.ts`.

use super::controller::{AgentToken, DeliveryKind, SettlementPlan, ToolJobsController};
use super::notice::*;
use super::render::*;
use super::schema::*;
use super::*;

fn job(status: JobStatus) -> JobView {
    JobView {
        id: "bash-1".into(),
        kind: "bash".into(),
        label: "x".into(),
        owner: None,
        output_limit_bytes: None,
        status,
        progress: None,
        detail: None,
        exit_code: None,
        started_at: 5.0,
        finished_at: None,
        output: JobOutputCoords {
            total: 0,
            earliest: 0,
            spill_paths: None,
        },
    }
}

fn chunk(at: u64, text: &str, channel: Option<JobChannel>, gap_before: bool) -> JobChunk {
    JobChunk {
        at,
        text: text.into(),
        channel,
        gap_before,
    }
}

fn settled_event(job: JobView) -> SettledEvent {
    SettledEvent {
        job,
        cause: JobSettleCause::Producer,
        awaited: false,
    }
}

fn config() -> ResolvedConfig {
    Config::default().resolve()
}

#[test]
fn status_line_fixtures() {
    assert_eq!(status_line(JobStatus::Running, None), "[status: running]");
    assert_eq!(
        status_line(JobStatus::Completed, Some("exit code: 0")),
        "[status: completed, exit code: 0]"
    );
}

#[test]
fn public_job_fixtures() {
    let mut live = job(JobStatus::Running);
    live.progress = Some("3/10 files".into());
    live.output.total = 12;
    let snapshot = public_job(&live);
    assert_eq!(snapshot.id, "bash-1");
    assert_eq!(snapshot.kind, "bash");
    assert_eq!(snapshot.label, "x");
    assert_eq!(snapshot.status, JobStatus::Running);
    assert_eq!(snapshot.detail.as_deref(), Some("3/10 files"));
    assert_eq!(snapshot.started_at, 5.0);
    assert_eq!(snapshot.finished_at, None);

    let mut settled = job(JobStatus::Completed);
    settled.detail = Some("exit code: 0".into());
    settled.finished_at = Some(9.0);
    let snapshot = public_job(&settled);
    assert_eq!(snapshot.detail.as_deref(), Some("exit code: 0"));
    assert_eq!(snapshot.finished_at, Some(9.0));
}

#[test]
fn render_model_delta_fixtures() {
    assert_eq!(render_model_delta(&[], false, &[]), "");
    assert_eq!(
        render_model_delta(&[], true, &[]),
        "[some output was dropped from memory; full output: (unavailable)]"
    );
    let chunks = vec![
        chunk(0, "a", None, false),
        chunk(1, "e1\n", Some(JobChannel::Stderr), false),
        chunk(3, "b", Some(JobChannel::Stdout), false),
        chunk(4, "log", Some(JobChannel::Log), false),
        chunk(14, "e2", Some(JobChannel::Stderr), false),
    ];
    assert_eq!(
        render_model_delta(&chunks, false, &[]),
        "ab\n[stderr]\ne1\ne2"
    );
    assert_eq!(
        render_model_delta(&[chunk(0, "tail", None, false)], true, &[]),
        "tail\n[some output was dropped from memory; full output: (unavailable)]"
    );
    assert_eq!(
        render_model_delta(&[chunk(0, "line\n", None, false)], true, &[]),
        "line\n[some output was dropped from memory; full output: (unavailable)]"
    );
    assert_eq!(
        render_model_delta(
            &[chunk(8, "tail", None, false)],
            true,
            &["/spill/out.log".into(), "/spill/err.log".into()]
        ),
        "tail\n[some output was dropped from memory; full output: /spill/out.log, /spill/err.log]"
    );
}

#[test]
fn producer_gap_reports_dropped_output() {
    let chunks = vec![chunk(0, "head", None, false), chunk(4, "tail", None, true)];
    assert_eq!(
        render_model_delta(&chunks, false, &["/spill/out.log".into()]),
        "headtail\n[some output was dropped from memory; full output: /spill/out.log]"
    );
}

#[test]
fn config_defaults_and_validation() {
    let resolved = Config::default().resolve();
    assert_eq!(resolved.wait_timeout_ms, 30_000.0);
    assert_eq!(resolved.max_wait_timeout_ms, 600_000.0);
    assert_eq!(resolved.completion_delivery, CompletionDelivery::Wakeup);
    assert_eq!(resolved.max_consecutive_wakes, None);
    assert_eq!(resolved.inline_output_bytes, 2048.0);
    assert!(validate_config(&resolved).is_ok());

    let mut bad = resolved;
    bad.wait_timeout_ms = 700_000.0;
    assert_eq!(
        validate_config(&bad).unwrap_err(),
        "tool-jobs: waitTimeoutMs (700000) exceeds maxWaitTimeoutMs (600000)"
    );

    let mut fractional = resolved;
    fractional.max_consecutive_wakes = Some(1.5);
    assert_eq!(
        validate_config(&fractional).unwrap_err(),
        "tool-jobs: maxConsecutiveWakes (1.5) must be a whole number of turns"
    );
}

#[test]
fn validate_job_id_rejects_empty() {
    assert_eq!(
        validate_job_id("").unwrap_err().0[0],
        "invalid job_id: expected a non-empty string, got \"\""
    );
    assert_eq!(validate_job_id("bash-1").unwrap(), "bash-1");
}

#[test]
fn validate_timeout_ms_rejects_non_positive() {
    assert!(validate_timeout_ms(None).is_ok());
    assert!(validate_timeout_ms(Some(100.0)).is_ok());
    assert_eq!(
        validate_timeout_ms(Some(0.0)).unwrap_err().0[0],
        "invalid timeout_ms: expected a positive number of milliseconds, got 0"
    );
    assert_eq!(
        validate_timeout_ms(Some(f64::NAN)).unwrap_err().0[0],
        "invalid timeout_ms: expected a positive number of milliseconds, got null"
    );
}

#[test]
fn completion_notice_kill_fixture() {
    // 'delivers the completion notice for a human kill, reason included'
    let mut j = job(JobStatus::Killed);
    j.id = "bash-1".into();
    j.label = "pnpm run watch".into();
    j.detail = Some("signal: SIGTERM; cancelled by the user".into());
    let notice = inline_completion_notice(&j, "", 2048).unwrap();
    assert_eq!(
        notice,
        "background job bash-1 (bash: pnpm run watch) finished [status: killed, signal: SIGTERM; cancelled by the user]. No new output."
    );
}

#[test]
fn inline_notice_output_fixture() {
    let mut j = job(JobStatus::Completed);
    j.detail = Some("exit code: 0".into());
    j.label = "pnpm test".into();
    let notice = inline_completion_notice(&j, "ok 3 tests\n", 2048).unwrap();
    assert_eq!(
        notice,
        "background job bash-1 (bash: pnpm test) finished [status: completed, exit code: 0]. Output:\nok 3 tests"
    );
}

#[test]
fn inline_notice_counts_utf8_bytes() {
    let mut j = job(JobStatus::Completed);
    j.id = format!("bash-{}", "0".repeat(16));
    j.label = "exact".into();
    let text = format!(
        "background job {} (bash: exact) finished [status: completed]. Output:\n日本語",
        j.id
    );
    let bound = text.len();
    assert_eq!(
        inline_completion_notice(&j, "日本語", bound).as_deref(),
        Some(text.as_str())
    );
    assert_eq!(inline_completion_notice(&j, "日本語", bound - 1), None);
    // inlineOutputBytes of 0 never inlines, but the bound is consulted first:
    assert_eq!(inline_completion_notice(&j, "日本語", 0), None);
}

#[test]
fn multiline_label_collapses_to_first_line() {
    let mut j = job(JobStatus::Completed);
    j.label = "cat > a.mjs <<'EOF\nrest of the script".into();
    assert_eq!(
        inline_completion_notice(&j, "", 2048).unwrap(),
        "background job bash-1 (bash: cat > a.mjs <<'EOF…) finished [status: completed]. No new output."
    );
}

#[test]
fn fit_completion_notice_fallback_ladder() {
    // Fits whole: no truncation.
    let mut j = job(JobStatus::Completed);
    j.label = "x".into();
    let complete = format!(
        "background job bash-1{}. Read its output with job_output.",
        notice_detail(&j)
    );
    j.output_limit_bytes = Some(complete.len() as u64);
    assert_eq!(fit_completion_notice(&j), complete);

    // Compact form when even the truncated detail cannot fit.
    let mut j = job(JobStatus::Completed);
    j.id = "test-task-2".into();
    j.label = "x".repeat(1_000);
    j.detail = Some("d".repeat(1_000));
    j.output_limit_bytes = Some(60);
    assert_eq!(
        fit_completion_notice(&j),
        "background job test-task-2\nDone; job_output."
    );

    // Recovery prose when even the id cannot fit.
    let mut j = job(JobStatus::Completed);
    j.id = format!("pty-send-{}", "0".repeat(16));
    j.label = "x".repeat(1_000);
    j.detail = Some("d".repeat(1_000));
    j.output_limit_bytes = Some(56);
    let notice = fit_completion_notice(&j);
    assert!(notice.len() <= 56);
    assert_eq!(notice, "background job ended; use job_list for id.");
}

#[test]
fn fit_completion_notice_exact_boundary_keeps_id() {
    let id = format!("test-task-{}", "0".repeat(16));
    let fixed = format!("background job {id}\n[notice truncated]\nDone; job_output.");
    let fixed_bytes = fixed.len();
    for extra in ["", " (t"] {
        let mut j = job(JobStatus::Completed);
        j.id = id.clone();
        j.kind = "test-task".into();
        j.label = "x".repeat(1_000);
        j.output_limit_bytes = Some((fixed_bytes + extra.len()) as u64);
        let notice = fit_completion_notice(&j);
        assert_eq!(
            notice,
            format!("background job {id}{extra}\n[notice truncated]\nDone; job_output.")
        );
        assert_eq!(notice.len(), fixed_bytes + extra.len());
    }
}

#[test]
fn completion_summary_is_bounded() {
    let mut j = job(JobStatus::Completed);
    j.kind = "test-task".into();
    j.label = "x".repeat(1_000);
    j.detail = Some("d".repeat(1_000));
    let summary = completion_summary(&j);
    assert_eq!(summary, format!("test-task {}…", "x".repeat(109)));
}

#[test]
fn fit_with_suffix_fixtures() {
    // Short enough: unchanged.
    assert_eq!(
        fit_with_suffix(
            "abc",
            "\n[status: running]",
            Some(100),
            "\n[output truncated]"
        ),
        "abc\n[status: running]"
    );
    // Unbounded: unchanged.
    assert_eq!(fit_with_suffix("abc", "", None, "\n[x]"), "abc");
    // Tail-truncated content ahead of the fixed suffix.
    let out = fit_with_suffix(
        "x".repeat(100).as_str(),
        "\n[status: running]",
        Some(40),
        "\n[output truncated]",
    );
    assert!(out.len() <= 40);
    assert!(out.ends_with("\n[output truncated]\n[status: running]"));
    // Already carrying the marker: not doubled.
    let content = format!("{}", "y".repeat(10)) + "[output truncated]";
    let out = fit_with_suffix(
        &content,
        "\n[status: running]",
        Some(200),
        "\n[output truncated]",
    );
    assert!(!out.contains("[output truncated]\n[output truncated]"));
}

#[test]
fn retain_cuts_are_utf8_safe() {
    let text = "ü".repeat(100); // 2 bytes each
    let tail = retain_tail(&text, 51);
    assert!(tail.len() <= 51);
    assert_eq!(tail.len() % 2, 0);
    let head = retain_head(&text, 51);
    assert!(head.len() <= 51);
    assert_eq!(head.len() % 2, 0);
    assert_eq!(retain_tail("abc", 10), "abc");
    assert_eq!(retain_head("abc", 10), "abc");
}

#[test]
fn read_body_combines_delta_result_and_snapshot() {
    let mut j = job(JobStatus::Completed);
    j.detail = Some("completed".into());
    let read = JobRead {
        chunks: vec![chunk(0, "partial\n", None, false)],
        lossy: false,
        result: Some("the answer".into()),
        job: j,
    };
    let (text, snapshot) = read_body(&read);
    assert_eq!(text, "partial\nthe answer");
    assert_eq!(snapshot.status, JobStatus::Completed);
}

#[test]
fn output_renderers_match_spec() {
    let mut j = job(JobStatus::Running);
    let snap = public_job(&j);
    assert_eq!(
        render_job_output_output("", &snap)[0]["text"]
            .as_str()
            .unwrap(),
        "(no new output)\n[status: running]"
    );
    assert_eq!(
        render_job_output_output("open\n", &snap)[0]["text"]
            .as_str()
            .unwrap(),
        "open\n[status: running]"
    );
    j.progress = Some("3/10 files".into());
    let snap = public_job(&j);
    assert_eq!(
        render_job_output_output("", &snap)[0]["text"]
            .as_str()
            .unwrap(),
        "(no new output)\n[status: running, 3/10 files]"
    );
    assert_eq!(
        render_job_list_output(&[])[0]["text"].as_str().unwrap(),
        "(no background jobs)"
    );
    let listed = render_job_list_output(&[snap.clone()])[0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(listed, "bash-1 [bash] running — x");
    assert_eq!(
        render_job_kill_output(KillOutcome::AlreadyFinished, &snap)[0]["text"]
            .as_str()
            .unwrap(),
        "job bash-1 had already finished [status: running, 3/10 files]"
    );
    assert_eq!(
        render_job_kill_output(KillOutcome::CancellationRequested, &snap)[0]["text"]
            .as_str()
            .unwrap(),
        "requested cancellation of job bash-1"
    );
}

#[test]
fn present_call_fixtures() {
    assert_eq!(
        present_job_output_call("bash-1"),
        dsh_prelude::serde_json::json!({
            "card": "generic",
            "title": "Read output from background job bash-1",
            "kind": "read",
            "rawInput": "bash-1",
        })
    );
    assert_eq!(
        present_job_list_call(),
        dsh_prelude::serde_json::json!({
            "card": "generic",
            "title": "List background jobs",
            "kind": "read",
        })
    );
    assert_eq!(
        present_job_kill_call("test-task-2"),
        dsh_prelude::serde_json::json!({
            "card": "generic",
            "title": "Kill background job test-task-2",
            "kind": "execute",
            "rawInput": "test-task-2",
        })
    );
}

#[test]
fn controller_skips_awaited_killed_and_teardown_settlements() {
    let mut controller = ToolJobsController::new(config());
    // Awaited settlements are already delivered by the waiter.
    let mut event = settled_event(job(JobStatus::Completed));
    event.awaited = true;
    assert!(
        controller
            .handle_event(&ToolJobsEvent::Settled(event))
            .is_none()
    );
    // The model's own kill is delivered by its tool result.
    controller.record_model_kill("bash-1");
    assert!(
        controller
            .handle_event(&ToolJobsEvent::Settled(settled_event(job(
                JobStatus::Killed
            ))))
            .is_none()
    );
    // A second settlement after removal clean-up delivers normally.
    controller.handle_event(&ToolJobsEvent::Removed {
        job: job(JobStatus::Killed),
    });
    assert!(
        controller
            .handle_event(&ToolJobsEvent::Settled(settled_event(job(
                JobStatus::Completed
            ))))
            .is_some()
    );
}

#[test]
fn controller_suppresses_settlements_for_released_reads() {
    let mut controller = ToolJobsController::new(config());
    controller.begin_released_read("bash-1");
    let event = settled_event(job(JobStatus::Completed));
    assert!(
        controller
            .handle_event(&ToolJobsEvent::Settled(event.clone()))
            .is_none()
    );
    // Two parallel waits: the settlement stays suppressed until the last read commits.
    controller.begin_released_read("bash-1");
    assert!(controller.end_released_read("bash-1").is_none());
    // The committing read path drops the suppression.
    controller.commit_released_read("bash-1");
    assert!(controller.end_released_read("bash-1").is_none());

    // A never-committing read delivers the suppressed settlement at once.
    controller.begin_released_read("bash-1");
    controller.suppressed_settlements_insert_for_test("bash-1", event.clone());
    assert_eq!(
        controller.end_released_read("bash-1").map(|e| e.job.id),
        Some("bash-1".to_string())
    );
}

#[test]
fn controller_plans_wakeup_injection_and_budget() {
    let mut controller = ToolJobsController::new(config());
    let mut j = job(JobStatus::Completed);
    j.owner = Some("sess-1".into());
    let event = settled_event(j);
    let agent = AgentToken(1);

    // Idle owner, unbounded budget: followup.
    let plan = controller.plan_delivery(&event, agent, Some(true), Some(String::new()), "m1");
    match plan {
        SettlementPlan::Deliver(delivery) => {
            assert_eq!(delivery.kind, DeliveryKind::Followup);
            assert!(delivery.text.starts_with("background job bash-1"));
        }
        other => panic!("expected delivery, got {other:?}"),
    }
    // Busy owner: injection either way.
    let plan = controller.plan_delivery(&event, agent, Some(false), Some(String::new()), "m2");
    assert!(matches!(
        plan,
        SettlementPlan::Deliver(SettlementDelivery {
            kind: DeliveryKind::Inject,
            ..
        })
    ));
    // No registered agent: dropped.
    assert_eq!(
        controller.plan_delivery(&event, agent, None, None, "m3"),
        SettlementPlan::Drop
    );
    // Teardown: dropped.
    let mut tearing = settled_event(job(JobStatus::Completed));
    tearing.cause = JobSettleCause::Teardown;
    tearing.job.owner = Some("sess-1".into());
    assert_eq!(
        controller.plan_delivery(&tearing, agent, Some(true), None, "m4"),
        SettlementPlan::Drop
    );
}

#[test]
fn controller_wake_budget_degrades_then_resets() {
    let mut resolved = config();
    resolved.max_consecutive_wakes = Some(2.0);
    let mut controller = ToolJobsController::new(resolved);
    let agent = AgentToken(7);
    let mut j = job(JobStatus::Completed);
    j.owner = Some("sess-1".into());
    let event = settled_event(j);

    let kind_of = |controller: &mut ToolJobsController, message_id: &str| match controller
        .plan_delivery(&event, agent, Some(true), Some(String::new()), message_id)
    {
        SettlementPlan::Deliver(delivery) => delivery.kind,
        SettlementPlan::Drop => panic!("unexpected drop"),
    };
    assert_eq!(kind_of(&mut controller, "m1"), DeliveryKind::Followup);
    assert_eq!(kind_of(&mut controller, "m2"), DeliveryKind::Followup);
    assert_eq!(kind_of(&mut controller, "m3"), DeliveryKind::Inject);
    // A user-authored claim refills the budget; a tool-jobs notice does not.
    controller.on_inbox_claimed(agent, false);
    assert_eq!(kind_of(&mut controller, "m4"), DeliveryKind::Inject);
    controller.on_inbox_claimed(agent, true);
    assert_eq!(kind_of(&mut controller, "m5"), DeliveryKind::Followup);
}

#[test]
fn controller_quiet_delivery_never_wakes() {
    let mut resolved = config();
    resolved.completion_delivery = CompletionDelivery::Quiet;
    let mut controller = ToolJobsController::new(resolved);
    let mut j = job(JobStatus::Completed);
    j.owner = Some("sess-1".into());
    let event = settled_event(j);
    match controller.plan_delivery(&event, AgentToken(1), Some(true), Some(String::new()), "m1") {
        SettlementPlan::Deliver(delivery) => assert_eq!(delivery.kind, DeliveryKind::Inject),
        other => panic!("expected delivery, got {other:?}"),
    }
}

#[test]
fn controller_withdraws_and_expires_pending_notices() {
    let mut controller = ToolJobsController::new(config());
    let mut j = job(JobStatus::Completed);
    j.owner = Some("sess-1".into());
    let event = settled_event(j);
    controller.plan_delivery(
        &event,
        AgentToken(1),
        Some(true),
        Some("held text".into()),
        "m1",
    );
    assert!(controller.pending_notice("bash-1").is_some());
    // A logged inline notice expires.
    controller.on_user_message_logged("sess-1", "m1");
    assert!(controller.pending_notice("bash-1").is_none());

    // A non-inline logged notice stays for `job_output`.
    let mut big = job(JobStatus::Completed);
    big.owner = Some("sess-1".into());
    big.output_limit_bytes = Some(10); // too small: never inline
    let event = settled_event(big);
    controller.plan_delivery(&event, AgentToken(1), Some(true), Some("held".into()), "m2");
    assert!(controller.pending_notice("bash-1").is_some());
    controller.on_user_message_logged("sess-1", "m2");
    assert!(controller.pending_notice("bash-1").is_some());
    let notice = controller.withdraw_notice("bash-1").unwrap();
    assert_eq!(notice.held.as_deref(), Some("held"));
    assert!(controller.pending_notice("bash-1").is_none());
}

#[test]
fn merge_released_detail_only_for_live_jobs() {
    let mut snapshot = public_job(&job(JobStatus::Running));
    merge_released_detail(&mut snapshot, RELEASED_BY_USER_STEERED);
    assert_eq!(snapshot.detail.as_deref(), Some("user steered"));
    snapshot.detail = Some("3/10".into());
    merge_released_detail(&mut snapshot, RELEASED_BY_USER_STEERED);
    assert_eq!(snapshot.detail.as_deref(), Some("3/10; user steered"));
    let mut settled = public_job(&job(JobStatus::Completed));
    merge_released_detail(&mut settled, RELEASED_BY_USER_STEERED);
    assert_eq!(settled.detail, None);
}

#[test]
fn finalize_job_output_rebounds_default_rendering() {
    let snapshot = public_job(&job(JobStatus::Running));
    let default = render_job_output_output("abc", &snapshot);
    let finalized = finalize_job_output_content("abc", &snapshot, &blocks(&default), 1024).unwrap();
    assert_eq!(
        finalized[0]["text"].as_str().unwrap(),
        "abc\n[status: running]"
    );
    // A non-default rendering falls back to single-text bounding.
    let custom = blocks(&[dsh_prelude::serde_json::json!({"type": "text", "text": "custom"})]);
    let finalized = finalize_job_output_content("abc", &snapshot, &custom, 1024).unwrap();
    assert_eq!(finalized[0]["text"].as_str().unwrap(), "custom");
}

fn blocks(value: &[dsh_prelude::serde_json::Value]) -> Vec<dsh_prelude::serde_json::Value> {
    value.to_vec()
}

#[test]
fn schemas_match_source_shape() {
    let schema = public_job_schema();
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(
        schema["properties"]["status"]["enum"],
        dsh_prelude::serde_json::json!(["running", "stopping", "completed", "killed", "failed"])
    );
    let output = job_output_output_schema();
    assert_eq!(output["properties"]["job"]["required"], true);
    let kill = job_kill_output_schema();
    assert_eq!(
        kill["properties"]["outcome"]["enum"],
        dsh_prelude::serde_json::json!(["cancellation-requested", "already-finished"])
    );
    assert_eq!(job_list_parameters(), dsh_prelude::serde_json::json!({}));
}

#[test]
fn verbatim_strings() {
    assert_eq!(NAME, "tool-jobs");
    assert_eq!(INJECT, ["tools", "jobs", "systemPrompt"]);
    assert_eq!(SYSTEM_PROMPT_SECTION, "tool:jobs");
    assert!(SYSTEM_PROMPT_TEXT.starts_with("Track every background job id you start."));
    assert!(SYSTEM_PROMPT_TEXT.contains("do not busy-poll or sleep on one"));
    assert_eq!(
        SYSTEM_PROMPT_RETIREMENT,
        "The background-job tools are no longer available. Their guidance no longer applies."
    );
    assert_eq!(
        JOB_OUTPUT_DESCRIPTION,
        "Read a background job: output since the previous read for stream jobs, or the result of a finished final-output job."
    );
}
