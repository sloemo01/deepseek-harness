use std::io::Read as _;

use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::serde_json::Value;

use crate::units::u017a::failure::InvalidDataError;
use crate::units::u017a::publish_route::{desktop_package_workflow, parse_desktop_publish_runners};
use crate::units::u017a::types::{DesktopAutoUpdateTarget, positive_id, repository_name};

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

fn positive_number(value: &Value, path: &str) -> Result<u64> {
    value
        .as_u64()
        .filter(|number| *number > 0)
        .ok_or_else(|| invalid(path, "too_small"))
}

fn string_field<'a>(
    map: &'a dsh_prelude::serde_json::Map<String, Value>,
    name: &str,
    path: &str,
) -> Result<&'a str> {
    map.get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(path, "invalid_type"))
}

#[derive(Clone, Debug)]
pub struct DesktopPackageSelection {
    pub run: Value,
    pub jobs: Vec<Value>,
    pub routes: Value,
    pub runner_name: String,
    pub runner_label: String,
}

fn parse_run(value: &Value) -> Result<(u64, u64, String, String, String)> {
    let run = obj(value, "run")?;
    let id = positive_number(run.get("id").unwrap_or(&Value::Null), "run.id")?;
    let attempt = positive_number(
        run.get("run_attempt").unwrap_or(&Value::Null),
        "run.run_attempt",
    )?;
    let head_sha = string_field(run, "head_sha", "run.head_sha")?;
    if head_sha.len() != 40
        || !head_sha
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, 'a'..='f'))
    {
        return Err(invalid("run.head_sha", "invalid_string"));
    }
    if string_field(run, "status", "run.status")? != "completed" {
        return Err(invalid("run.status", "invalid_literal"));
    }
    string_field(run, "conclusion", "run.conclusion")?;
    if string_field(run, "event", "run.event")? != "workflow_dispatch" {
        return Err(invalid("run.event", "invalid_literal"));
    }
    let path = string_field(run, "path", "run.path")?;
    if ![
        desktop_package_workflow(DesktopAutoUpdateTarget::MacArm64),
        desktop_package_workflow(DesktopAutoUpdateTarget::MacX64),
        desktop_package_workflow(DesktopAutoUpdateTarget::WinX64),
    ]
    .contains(&path)
    {
        return Err(invalid("run.path", "invalid_enum_value"));
    }
    let repository = obj(
        run.get("repository").unwrap_or(&Value::Null),
        "run.repository",
    )?;
    let full_name = string_field(repository, "full_name", "run.repository.full_name")?;
    Ok((
        id,
        attempt,
        head_sha.to_string(),
        path.to_string(),
        full_name.to_string(),
    ))
}

#[derive(Clone, Debug)]
struct PackageJob {
    name: String,
    run_attempt: u64,
    runner_name: Option<String>,
    conclusion: Option<String>,
    raw: Value,
}

fn parse_jobs_pages(value: &Value) -> Result<Vec<PackageJob>> {
    let pages = value
        .as_array()
        .ok_or_else(|| invalid("jobs", "invalid_type"))?;
    let mut output = Vec::new();
    for page in pages {
        let page = obj(page, "jobs")?;
        let jobs = page
            .get("jobs")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("jobs.jobs", "invalid_type"))?;
        for job_value in jobs {
            let job = obj(job_value, "jobs.job")?;
            output.push(PackageJob {
                name: string_field(job, "name", "jobs.name")?.to_string(),
                run_attempt: positive_number(
                    job.get("run_attempt").unwrap_or(&Value::Null),
                    "jobs.run_attempt",
                )?,
                runner_name: match job.get("runner_name") {
                    Some(Value::String(value)) => Some(value.clone()),
                    Some(Value::Null) | None => None,
                    _ => return Err(invalid("jobs.runner_name", "invalid_type")),
                },
                conclusion: match job.get("conclusion") {
                    Some(Value::String(value)) => Some(value.clone()),
                    Some(Value::Null) | None => None,
                    _ => return Err(invalid("jobs.conclusion", "invalid_type")),
                },
                raw: job_value.clone(),
            });
        }
    }
    Ok(output)
}

fn parse_inputs(value: &Value) -> Result<(String, Option<String>)> {
    let inputs = obj(value, "inputs")?;
    let run_id = string_field(inputs, "package_run_id", "inputs.package_run_id")?;
    if !positive_id(run_id) {
        return Err(invalid("inputs.package_run_id", "invalid_string"));
    }
    let attempt = match inputs.get("package_run_attempt") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) if value.is_empty() => None,
        Some(Value::String(value)) if positive_id(value) => Some(value.clone()),
        _ => return Err(invalid("inputs.package_run_attempt", "invalid_string")),
    };
    Ok((run_id.to_string(), attempt))
}

/// Read GitHub evidence for one explicit attempt, or the latest attempt without falling back after failure.
pub fn select_desktop_package(
    repository: &str,
    inputs_value: &Value,
    routes_value: &Value,
    api: &dyn Fn(&str, bool) -> Result<Value>,
) -> Result<DesktopPackageSelection> {
    if !repository_name(repository) {
        return Err(anyhow!("desktop publish: invalid repository"));
    }
    let (run_id, explicit_attempt) = parse_inputs(inputs_value)?;
    let base = format!("repos/{repository}/actions/runs/{run_id}");
    let attempt = match explicit_attempt {
        Some(attempt) => attempt,
        None => {
            let latest = api(&base, false)?;
            positive_number(
                obj(&latest, "run")?
                    .get("run_attempt")
                    .unwrap_or(&Value::Null),
                "run.run_attempt",
            )?
            .to_string()
        }
    };
    let mut run_value = api(&format!("{base}/attempts/{attempt}"), false)?;
    let mut parsed_run = parse_run(&run_value)?;
    if parsed_run.0.to_string() != run_id
        || parsed_run.1.to_string() != attempt
        || parsed_run.4 != repository
    {
        return Err(anyhow!(
            "desktop publish: selected run or attempt does not match GitHub evidence"
        ));
    }
    let mut jobs = parse_jobs_pages(&api(
        &format!("{base}/attempts/{attempt}/jobs?per_page=100"),
        true,
    )?)?;
    let mut packages = jobs
        .iter()
        .filter(|job| job.name == "package")
        .cloned()
        .collect::<Vec<_>>();
    let attempt_number = attempt.parse::<u64>()?;
    if packages.is_empty() || packages.iter().all(|job| job.run_attempt < attempt_number) {
        let mut history =
            parse_jobs_pages(&api(&format!("{base}/jobs?filter=all&per_page=100"), true)?)?
                .into_iter()
                .filter(|job| job.name == "package" && job.run_attempt <= attempt_number)
                .collect::<Vec<_>>();
        history.sort_by(|left, right| right.run_attempt.cmp(&left.run_attempt));
        let Some(original) = history.first().cloned() else {
            return Err(anyhow!(
                "desktop publish: latest original package job was not successful"
            ));
        };
        if original.conclusion.as_deref() != Some("success") {
            return Err(anyhow!(
                "desktop publish: latest original package job was not successful"
            ));
        }
        let selected = parsed_run.clone();
        run_value = api(&format!("{base}/attempts/{}", original.run_attempt), false)?;
        parsed_run = parse_run(&run_value)?;
        if parsed_run.0.to_string() != run_id
            || parsed_run.1 != original.run_attempt
            || parsed_run.4 != repository
            || parsed_run.2 != selected.2
            || parsed_run.3 != selected.3
        {
            return Err(anyhow!(
                "desktop publish: original build identity differs from GitHub evidence"
            ));
        }
        jobs = parse_jobs_pages(&api(
            &format!("{base}/attempts/{}/jobs?per_page=100", original.run_attempt),
            true,
        )?)?;
        packages = jobs
            .iter()
            .filter(|job| job.name == "package")
            .cloned()
            .collect();
    }
    let packages = packages
        .into_iter()
        .filter(|job| {
            job.run_attempt == parsed_run.1
                && job.conclusion.as_deref() == Some("success")
                && job.runner_name.is_some()
        })
        .collect::<Vec<_>>();
    if packages.len() != 1 {
        return Err(anyhow!(
            "desktop publish: expected one successful package job"
        ));
    }
    let runner_name = packages[0].runner_name.clone().unwrap_or_default();
    let routes = parse_desktop_publish_runners(routes_value)?;
    let route = routes.get(&runner_name);
    let target = [
        DesktopAutoUpdateTarget::MacArm64,
        DesktopAutoUpdateTarget::MacX64,
        DesktopAutoUpdateTarget::WinX64,
    ]
    .into_iter()
    .find(|target| desktop_package_workflow(*target) == parsed_run.3);
    if route.is_none()
        || target.is_none()
        || !route.is_some_and(|route| route.target.contains(&target.unwrap()))
    {
        return Err(anyhow!(
            "desktop publish: original machine has no configured publishing route"
        ));
    }
    let labels = routes
        .values()
        .map(|route| route.label.as_str())
        .collect::<std::collections::HashSet<_>>();
    if labels.len() != routes.len() {
        return Err(anyhow!(
            "desktop publish: each configured machine needs its own unique runner label"
        ));
    }
    Ok(DesktopPackageSelection {
        run: run_value,
        jobs: jobs.into_iter().map(|job| job.raw).collect(),
        routes: routes_value.clone(),
        runner_name,
        runner_label: route.expect("checked route").label.clone(),
    })
}

/// Read GitHub JSON with bounded execution and output size using the `gh` CLI.
pub fn desktop_publish_api(path: &str, paginate: bool) -> Result<Value> {
    let mut command = std::process::Command::new("gh");
    command.arg("api");
    if paginate {
        command.arg("--paginate").arg("--slurp");
    }
    command.arg(path);
    command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = command.spawn()?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("desktop publish: gh stdout unavailable"))?;
    let output = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if let Some(status) = child.try_wait()? {
            let bytes = output
                .join()
                .map_err(|_| anyhow!("desktop publish: gh output reader failed"))??;
            if bytes.len() > 8 * 1024 * 1024 {
                return Err(anyhow!(
                    "desktop publish: GitHub response exceeded output limit"
                ));
            }
            if !status.success() {
                return Err(anyhow!(
                    "desktop publish: GitHub verification request failed"
                ));
            }
            return Ok(dsh_prelude::serde_json::from_slice(&bytes)?);
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(anyhow!(
                "desktop publish: GitHub verification request timed out"
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
