use std::collections::{HashMap, HashSet};

use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::serde_json::Value;

use crate::units::u017a::failure::InvalidDataError;
use crate::units::u017a::release_store::{expected_qualification, valid_production_source_ref};
use crate::units::u017a::types::{
    DesktopAutoUpdateTarget, DesktopPackageQualification, DesktopPublishPreset,
    DesktopPublishRoute, DesktopPublishRunnerRoute, DesktopUpdateChannel,
};

fn invalid(path: &str, code: &str) -> dsh_prelude::anyhow::Error {
    InvalidDataError::new(path, code).into()
}

fn obj<'a>(
    value: &'a Value,
    path: &str,
) -> Result<&'a dsh_prelude::serde_json::Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| invalid(path, "invalid_type"))
}

fn string<'a>(
    map: &'a dsh_prelude::serde_json::Map<String, Value>,
    name: &str,
    path: &str,
) -> Result<&'a str> {
    map.get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(path, "invalid_type"))
}

fn positive_number(
    map: &dsh_prelude::serde_json::Map<String, Value>,
    name: &str,
    path: &str,
) -> Result<u64> {
    map.get(name)
        .and_then(Value::as_u64)
        .filter(|value| *value > 0)
        .ok_or_else(|| invalid(path, "too_small"))
}

fn positive_id_string(value: &str) -> bool {
    crate::units::u017a::types::positive_id(value)
}

fn parse_target(value: &str) -> Result<DesktopAutoUpdateTarget> {
    DesktopAutoUpdateTarget::from_str(value).ok_or_else(|| invalid("target", "invalid_enum_value"))
}

fn parse_channel(value: &str) -> Result<DesktopUpdateChannel> {
    match value {
        "nightly" => Ok(DesktopUpdateChannel::Nightly),
        "stable" => Ok(DesktopUpdateChannel::Stable),
        _ => Err(invalid("channel", "invalid_enum_value")),
    }
}

fn parse_preset(value: &str) -> Result<DesktopPublishPreset> {
    match value {
        "test" => Ok(DesktopPublishPreset::Test),
        "production" => Ok(DesktopPublishPreset::Production),
        _ => Err(invalid("preset", "invalid_enum_value")),
    }
}

fn parse_qualification(value: &str) -> Result<DesktopPackageQualification> {
    match value {
        "signed" => Ok(DesktopPackageQualification::Signed),
        "notarized" => Ok(DesktopPackageQualification::Notarized),
        "unsigned" => Ok(DesktopPackageQualification::Unsigned),
        "unnotarized" => Ok(DesktopPackageQualification::Unnotarized),
        _ => Err(invalid("qualification", "invalid_enum_value")),
    }
}

/// Return rebuilding instructions for debugging packages.
pub fn desktop_publish_qualification_error(qualification: &str) -> Option<String> {
    let remedy = match qualification {
        "unsigned" => "该包未签名（unsigned）。请重新运行 Windows 打包并选择 signing=signed。",
        "unnotarized" => {
            "该包跳过了公证（unnotarized）。请重新运行 macOS 打包，取消勾选“跳过公证”，完成公证和 stapling。"
        }
        _ => return None,
    };
    Some(format!(
        "desktop publish: {remedy}当前产物仅限内部调试，不能发布到 test 或 production，也不能用于自动更新。打包成功后使用新的 run ID / attempt 发布；重跑当前发布任务无效。"
    ))
}

/// Approved packaging workflows and machine publication targets.
pub fn desktop_package_workflow(target: DesktopAutoUpdateTarget) -> &'static str {
    match target {
        DesktopAutoUpdateTarget::MacArm64 => ".github/workflows/macos-package.yml",
        DesktopAutoUpdateTarget::MacX64 => ".github/workflows/macos-intel-package.yml",
        DesktopAutoUpdateTarget::WinX64 => ".github/workflows/windows-package.yml",
    }
}

/// Parse administrator-maintained runner-name to unique-label mapping.
pub fn parse_desktop_publish_runners(
    value: &Value,
) -> Result<HashMap<String, DesktopPublishRunnerRoute>> {
    let map = obj(value, "routes")?;
    let mut routes = HashMap::new();
    for (runner, route_value) in map {
        let route_map = obj(route_value, runner)?;
        let label = string(route_map, "label", "label")?;
        if !label.starts_with("dsh-")
            || label.len() <= 4
            || !label[4..]
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(invalid("label", "invalid_string"));
        }
        let targets_value = route_map
            .get("target")
            .ok_or_else(|| invalid("target", "invalid_type"))?;
        let raw_targets = if let Some(target) = targets_value.as_str() {
            vec![target.to_string()]
        } else if let Some(array) = targets_value.as_array() {
            if array.is_empty() {
                return Err(invalid("target", "too_small"));
            }
            array
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_string)
                        .ok_or_else(|| invalid("target", "invalid_type"))
                })
                .collect::<Result<Vec<_>>>()?
        } else {
            return Err(invalid("target", "invalid_type"));
        };
        let mut target = Vec::new();
        for raw in raw_targets {
            target.push(parse_target(&raw)?);
        }
        routes.insert(
            runner.clone(),
            DesktopPublishRunnerRoute {
                label: label.to_string(),
                target,
            },
        );
    }
    Ok(routes)
}

struct RouteEvidence {
    run_id: u64,
    run_attempt: u64,
    head_sha: String,
    path: String,
    repository: String,
    source_repository: String,
    source_run_id: String,
    source_attempt: String,
    commit: String,
    workflow_commit: String,
    source_ref: String,
    channel: DesktopUpdateChannel,
    runner_name: String,
    target: DesktopAutoUpdateTarget,
    preset: DesktopPublishPreset,
    qualification: DesktopPackageQualification,
}

fn validate_hex40(value: &str) -> bool {
    value.len() == 40
        && value
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, 'a'..='f'))
}

fn parse_evidence(
    run_value: &Value,
    request_value: &Value,
    jobs_value: &Value,
) -> Result<(RouteEvidence, Vec<(String, Option<String>, Option<String>)>)> {
    let run = obj(run_value, "run")?;
    let run_id = positive_number(run, "id", "run.id")?;
    let run_attempt = positive_number(run, "run_attempt", "run.run_attempt")?;
    let head_sha = string(run, "head_sha", "run.head_sha")?;
    if !validate_hex40(head_sha) {
        return Err(invalid("run.head_sha", "invalid_string"));
    }
    let path = string(run, "path", "run.path")?.to_string();
    if string(run, "event", "run.event")? != "workflow_dispatch" {
        return Err(invalid("run.event", "invalid_literal"));
    }
    let repository = obj(
        run.get("repository")
            .ok_or_else(|| invalid("run.repository", "invalid_type"))?,
        "run.repository",
    )?;
    let run_repository = string(repository, "full_name", "run.repository.full_name")?.to_string();

    let request = obj(request_value, "request")?;
    let source = obj(
        request
            .get("source")
            .ok_or_else(|| invalid("source", "invalid_type"))?,
        "source",
    )?;
    let source_repository = string(source, "repository", "source.repository")?.to_string();
    let source_run_id = string(source, "runId", "source.runId")?.to_string();
    let source_attempt = string(source, "attempt", "source.attempt")?.to_string();
    if !positive_id_string(&source_run_id) || !positive_id_string(&source_attempt) {
        return Err(invalid("source.runId", "invalid_string"));
    }
    let commit = string(source, "commit", "source.commit")?;
    if !validate_hex40(commit) {
        return Err(invalid("source.commit", "invalid_string"));
    }
    let workflow_commit = string(source, "workflowCommit", "source.workflowCommit")?.to_string();
    if !validate_hex40(&workflow_commit) {
        return Err(invalid("source.workflowCommit", "invalid_string"));
    }
    let source_ref = string(source, "sourceRef", "source.sourceRef")?;
    if source_ref.is_empty() {
        return Err(invalid("source.sourceRef", "too_small"));
    }
    let channel = parse_channel(string(source, "channel", "source.channel")?)?;
    let runner_name = string(source, "runnerName", "source.runnerName")?.to_string();
    let target = parse_target(string(source, "target", "source.target")?)?;
    let preset = parse_preset(string(source, "preset", "source.preset")?)?;
    let qualification =
        parse_qualification(string(source, "qualification", "source.qualification")?)?;
    if preset == DesktopPublishPreset::Production && !valid_production_source_ref(source_ref) {
        return Err(InvalidDataError::message("Production source must be master or dsh-v*").into());
    }

    let jobs_value = jobs_value
        .as_array()
        .ok_or_else(|| invalid("jobs", "invalid_type"))?;
    let mut jobs = Vec::new();
    for job_value in jobs_value {
        let job = obj(job_value, "jobs")?;
        jobs.push((
            string(job, "name", "jobs.name")?.to_string(),
            match job.get("runner_name") {
                Some(Value::String(value)) => Some(value.clone()),
                Some(Value::Null) | None => None,
                _ => return Err(invalid("jobs.runner_name", "invalid_type")),
            },
            match job.get("conclusion") {
                Some(Value::String(value)) => Some(value.clone()),
                Some(Value::Null) | None => None,
                _ => return Err(invalid("jobs.conclusion", "invalid_type")),
            },
        ));
    }

    Ok((
        RouteEvidence {
            run_id,
            run_attempt,
            head_sha: head_sha.to_string(),
            path,
            repository: run_repository,
            source_repository,
            source_run_id,
            source_attempt,
            commit: commit.to_string(),
            workflow_commit,
            source_ref: source_ref.to_string(),
            channel,
            runner_name,
            target,
            preset,
            qualification,
        },
        jobs,
    ))
}

/// Match a locally retained manifest to GitHub's attempt/job evidence and configured machine labels.
pub fn resolve_desktop_publish_route(
    repository: &str,
    run_value: &Value,
    request_value: &Value,
    jobs_value: &Value,
    routes_value: &Value,
) -> Result<DesktopPublishRoute> {
    let (evidence, jobs) = parse_evidence(run_value, request_value, jobs_value)?;
    if let Some(diagnostic) = desktop_publish_qualification_error(evidence.qualification.as_str()) {
        return Err(anyhow!(diagnostic));
    }
    let routes = parse_desktop_publish_runners(routes_value)?;
    let workflow = desktop_package_workflow(evidence.target);
    if evidence.repository != repository
        || evidence.source_repository != repository
        || evidence.path != workflow
        || evidence.source_run_id != evidence.run_id.to_string()
        || evidence.source_attempt != evidence.run_attempt.to_string()
        || evidence.workflow_commit != evidence.head_sha
        || evidence.qualification != expected_qualification(evidence.target)
    {
        return Err(anyhow!(
            "desktop publish: request does not match the successful packaging attempt"
        ));
    }
    let Some(route) = routes.get(&evidence.runner_name) else {
        return Err(anyhow!(
            "desktop publish: original machine has no configured publishing route"
        ));
    };
    if !route.target.contains(&evidence.target) {
        return Err(anyhow!(
            "desktop publish: original machine has no configured publishing route"
        ));
    }
    let labels = routes
        .values()
        .map(|route| route.label.as_str())
        .collect::<HashSet<_>>();
    if labels.len() != routes.len() {
        return Err(anyhow!(
            "desktop publish: each configured machine needs its own unique runner label"
        ));
    }
    let matches = jobs
        .iter()
        .filter(|(name, runner, conclusion)| {
            name == "package"
                && runner.as_deref() == Some(evidence.runner_name.as_str())
                && conclusion.as_deref() == Some("success")
        })
        .count();
    if matches != 1 {
        return Err(anyhow!(
            "desktop publish: original job does not establish a single successful packaging runner"
        ));
    }
    Ok(DesktopPublishRoute {
        run_id: evidence.source_run_id,
        attempt: evidence.source_attempt,
        commit: evidence.commit,
        source_ref: evidence.source_ref,
        channel: evidence.channel,
        runner_name: evidence.runner_name,
        runner_label: route.label.clone(),
        target: evidence.target,
        preset: evidence.preset,
    })
}
