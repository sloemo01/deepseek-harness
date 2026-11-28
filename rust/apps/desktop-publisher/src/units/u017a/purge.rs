use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::async_trait;
use dsh_prelude::chrono::{DateTime, TimeZone, Utc};

use crate::units::u017a::types::{
    DesktopPurgeConfig, DesktopPurgeExecutionError, DesktopPurgeRecord, DesktopPurgeRecoveryPolicy,
    DesktopPurgeStatus,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatePurgeTaskRequest {
    pub zone_id: String,
    pub task_type: String,
    pub targets: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CreatePurgeTaskResponse {
    pub job_id: Option<String>,
    pub failed_list: Vec<dsh_prelude::serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PurgeTaskFilter {
    pub name: String,
    pub values: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DescribePurgeTasksRequest {
    pub zone_id: String,
    pub limit: u32,
    pub offset: u32,
    pub filters: Vec<PurgeTaskFilter>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PurgeTask {
    pub job_id: Option<String>,
    pub status: Option<String>,
    pub target: Option<String>,
    pub task_type: Option<String>,
    pub create_time: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DescribePurgeTasksResponse {
    pub tasks: Option<Vec<PurgeTask>>,
    pub total_count: Option<u64>,
}

/// SDK requests used by the recovery owner.
#[async_trait]
pub trait DesktopPurgeRecoveryClient: Send + Sync {
    async fn create_purge_task(
        &self,
        request: CreatePurgeTaskRequest,
    ) -> Result<CreatePurgeTaskResponse>;
    async fn describe_purge_tasks(
        &self,
        request: DescribePurgeTasksRequest,
    ) -> Result<DescribePurgeTasksResponse>;
}

/// Clock, persistence, and timing policy supplied by the owning entrypoint.
#[async_trait]
pub trait DesktopPurgeRecoveryHooks: Send {
    fn now(&self) -> u64;
    async fn sleep(&mut self, milliseconds: u64) -> Result<()>;
    async fn save(&mut self, record: &DesktopPurgeRecord) -> Result<()>;
}

fn iso_from_ms(ms: u64) -> String {
    Utc.timestamp_millis_opt(ms as i64)
        .single()
        .unwrap_or_else(Utc::now)
        .to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true)
}

fn parse_iso_ms(value: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.timestamp_millis())
}

fn failed_status(status: DesktopPurgeStatus) -> bool {
    matches!(
        status,
        DesktopPurgeStatus::Failed | DesktopPurgeStatus::Timeout | DesktopPurgeStatus::Canceled
    )
}

fn usable_job_id(job_id: &str, config: &DesktopPurgeConfig) -> bool {
    !job_id.is_empty()
        && job_id.len() <= 128
        && job_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        && !job_id.contains(&config.secret_id)
        && !job_id.contains(&config.secret_key)
}

fn unknown(record: &DesktopPurgeRecord, observed_at: &str, diagnostic: &str) -> DesktopPurgeRecord {
    DesktopPurgeRecord {
        status: DesktopPurgeStatus::Unknown,
        observed_at: Some(observed_at.to_string()),
        diagnostic: Some(diagnostic.to_string()),
        ..record.clone()
    }
}

async fn observe(
    record: &DesktopPurgeRecord,
    client: &dyn DesktopPurgeRecoveryClient,
    now: u64,
    config: &DesktopPurgeConfig,
) -> DesktopPurgeRecord {
    let observed_at = iso_from_ms(now);
    let mut matches = Vec::new();
    let query_result: Result<()> = async {
        let mut offset = 0_u32;
        loop {
            let request = if let Some(job_id) = &record.job_id {
                DescribePurgeTasksRequest {
                    zone_id: record.zone_id.clone(),
                    limit: 1000,
                    offset,
                    filters: vec![PurgeTaskFilter {
                        name: "job-id".to_string(),
                        values: vec![job_id.clone()],
                    }],
                    ..Default::default()
                }
            } else {
                let submitted = parse_iso_ms(&record.submitted_at).unwrap_or(i64::MAX);
                DescribePurgeTasksRequest {
                    zone_id: record.zone_id.clone(),
                    limit: 1000,
                    offset,
                    start_time: Some(record.submitted_at.clone()),
                    end_time: Some(iso_from_ms((now as i64).min(submitted + 120_000) as u64)),
                    ..Default::default()
                }
            };
            let response = client.describe_purge_tasks(request).await?;
            let (Some(tasks), Some(total_count)) = (response.tasks, response.total_count) else {
                return Err(anyhow!("invalid query response"));
            };
            for task in &tasks {
                if task.target.as_deref() != Some(record.public_url.as_str())
                    || task.task_type.as_deref() != Some("purge_url")
                {
                    continue;
                }
                let time_matches = if let Some(job_id) = &record.job_id {
                    task.job_id.as_deref() == Some(job_id.as_str())
                } else {
                    task.create_time
                        .as_deref()
                        .and_then(parse_iso_ms)
                        .is_some_and(|created| {
                            let submitted = parse_iso_ms(&record.submitted_at).unwrap_or(i64::MAX);
                            created >= submitted && created <= submitted + 120_000
                        })
                };
                if time_matches {
                    matches.push(task.clone());
                }
            }
            offset += tasks.len() as u32;
            if offset as u64 >= total_count {
                break;
            }
            if tasks.is_empty() || offset >= 10_000 {
                return Err(anyhow!("task history could not be fully inspected"));
            }
        }
        Ok(())
    }
    .await;
    if let Err(error) = query_result {
        return unknown(
            record,
            &observed_at,
            if error.to_string() == "invalid query response" {
                "invalid query response"
            } else if error.to_string() == "task history could not be fully inspected" {
                "task history could not be fully inspected"
            } else {
                "task query failed; check EdgeOne history and DescribePurgeTasks permission"
            },
        );
    }
    if matches.is_empty() {
        return unknown(
            record,
            &observed_at,
            if record.job_id.is_some() {
                "accepted task not found in query history; execution result unconfirmed"
            } else {
                "no matching submission found; purge may not have been submitted; inspect EdgeOne history before manual recovery"
            },
        );
    }
    if matches.len() != 1 {
        return unknown(
            record,
            &observed_at,
            "multiple matching submissions found; cannot identify this submission",
        );
    }
    let task = &matches[0];
    let Some(job_id) = task
        .job_id
        .as_deref()
        .filter(|job_id| usable_job_id(job_id, config))
    else {
        return unknown(record, &observed_at, "query returned no usable task ID");
    };
    let status = match task.status.as_deref() {
        Some("processing") => DesktopPurgeStatus::Processing,
        Some("success") => DesktopPurgeStatus::Success,
        Some("failed") => DesktopPurgeStatus::Failed,
        Some("timeout") => DesktopPurgeStatus::Timeout,
        Some("canceled") => DesktopPurgeStatus::Canceled,
        _ => {
            return unknown(
                record,
                &observed_at,
                "query returned an unknown task status",
            );
        }
    };
    DesktopPurgeRecord {
        zone_id: record.zone_id.clone(),
        public_url: record.public_url.clone(),
        submitted_at: record.submitted_at.clone(),
        job_id: Some(job_id.to_string()),
        status,
        observed_at: Some(observed_at),
        diagnostic: None,
    }
}

/// Submit at most once, or reconcile an earlier submission, then observe bounded completion.
pub async fn recover_desktop_purge(
    config: &DesktopPurgeConfig,
    previous: Option<DesktopPurgeRecord>,
    client: &dyn DesktopPurgeRecoveryClient,
    policy: DesktopPurgeRecoveryPolicy,
    hooks: &mut dyn DesktopPurgeRecoveryHooks,
) -> Result<DesktopPurgeRecord> {
    if policy.interval_ms == 0 {
        return Err(anyhow!("website cache purge: invalid observation budget"));
    }
    if let Some(record) = &previous {
        if record.zone_id != config.zone_id || record.public_url != config.public_url {
            return Err(anyhow!(
                "website cache purge: saved destination differs from selected publication"
            ));
        }
    }
    let mut record = previous;
    let mut observed_previous = false;
    if let Some(existing) = record {
        let observed = observe(&existing, client, hooks.now(), config).await;
        hooks.save(&observed).await?;
        if observed.status == DesktopPurgeStatus::Success {
            return Ok(observed);
        }
        if failed_status(observed.status) {
            if !policy.allow_resubmit {
                return Err(DesktopPurgeExecutionError::new(observed.status).into());
            }
            record = None;
            observed_previous = false;
        } else {
            record = Some(observed);
            observed_previous = true;
        }
    }
    if record.is_none() {
        let mut current = DesktopPurgeRecord {
            zone_id: config.zone_id.clone(),
            public_url: config.public_url.clone(),
            submitted_at: iso_from_ms((hooks.now() / 1000) * 1000),
            job_id: None,
            status: DesktopPurgeStatus::Pending,
            observed_at: None,
            diagnostic: None,
        };
        hooks.save(&current).await?;
        let response = client
            .create_purge_task(CreatePurgeTaskRequest {
                zone_id: config.zone_id.clone(),
                task_type: "purge_url".to_string(),
                targets: vec![config.public_url.clone()],
            })
            .await
            .ok();
        if response
            .as_ref()
            .is_some_and(|response| !response.failed_list.is_empty())
        {
            current.status = DesktopPurgeStatus::Failed;
        } else if let Some(job_id) = response
            .as_ref()
            .and_then(|response| response.job_id.as_deref())
            .filter(|job_id| usable_job_id(job_id, config))
        {
            current.status = DesktopPurgeStatus::Processing;
            current.job_id = Some(job_id.to_string());
        } else {
            current.status = DesktopPurgeStatus::Unknown;
            current.diagnostic =
                Some("submission acceptance unconfirmed; checking task history".to_string());
        }
        hooks.save(&current).await?;
        if failed_status(current.status) {
            return Err(DesktopPurgeExecutionError::new(current.status).into());
        }
        record = Some(current);
    }
    let Some(mut current) = record else {
        return Err(anyhow!("website cache purge: invalid observation budget"));
    };
    let deadline = hooks.now() + policy.wait_ms;
    let mut extra_query = false;
    loop {
        let observed = if observed_previous {
            current.clone()
        } else {
            observe(&current, client, hooks.now(), config).await
        };
        observed_previous = false;
        current = observed;
        hooks.save(&current).await?;
        if current.status == DesktopPurgeStatus::Success {
            return Ok(current);
        }
        if failed_status(current.status) {
            return Err(DesktopPurgeExecutionError::new(current.status).into());
        }
        if extra_query {
            current = DesktopPurgeRecord {
                status: DesktopPurgeStatus::Unknown,
                diagnostic: Some(current.diagnostic.clone().unwrap_or_else(|| {
                    if hooks.now() >= deadline {
                        "observation deadline exceeded".to_string()
                    } else {
                        "task still processing after an additional query".to_string()
                    }
                })),
                ..current
            };
            hooks.save(&current).await?;
            return Ok(current);
        }
        if current.status == DesktopPurgeStatus::Unknown || hooks.now() >= deadline {
            extra_query = true;
        }
        hooks.sleep(policy.interval_ms).await?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Client {
        create_calls: Mutex<u32>,
        describe_calls: Mutex<u32>,
        fail_create: bool,
    }

    #[async_trait]
    impl DesktopPurgeRecoveryClient for Client {
        async fn create_purge_task(
            &self,
            _request: CreatePurgeTaskRequest,
        ) -> Result<CreatePurgeTaskResponse> {
            *self.create_calls.lock().unwrap() += 1;
            if self.fail_create {
                Err(anyhow!("network lost after submission"))
            } else {
                Ok(CreatePurgeTaskResponse {
                    job_id: Some("job-1".to_string()),
                    failed_list: Vec::new(),
                })
            }
        }
        async fn describe_purge_tasks(
            &self,
            _request: DescribePurgeTasksRequest,
        ) -> Result<DescribePurgeTasksResponse> {
            *self.describe_calls.lock().unwrap() += 1;
            Ok(DescribePurgeTasksResponse {
                tasks: Some(Vec::new()),
                total_count: Some(0),
            })
        }
    }

    struct Hooks {
        now: u64,
        saves: usize,
    }

    #[async_trait]
    impl DesktopPurgeRecoveryHooks for Hooks {
        fn now(&self) -> u64 {
            self.now
        }
        async fn sleep(&mut self, milliseconds: u64) -> Result<()> {
            self.now += milliseconds;
            Ok(())
        }
        async fn save(&mut self, _record: &DesktopPurgeRecord) -> Result<()> {
            self.saves += 1;
            Ok(())
        }
    }

    fn config() -> DesktopPurgeConfig {
        DesktopPurgeConfig {
            zone_id: "zone-test".to_string(),
            public_url: "https://example.com/installer.exe".to_string(),
            secret_id: "secret-id".to_string(),
            secret_key: "secret-key".to_string(),
        }
    }

    #[tokio::test]
    async fn ambiguous_submission_is_queried_once_more_and_never_resubmitted() {
        let client = Client {
            create_calls: Mutex::new(0),
            describe_calls: Mutex::new(0),
            fail_create: true,
        };
        let mut hooks = Hooks {
            now: 1_700_000_000_123,
            saves: 0,
        };
        let result = recover_desktop_purge(
            &config(),
            None,
            &client,
            DesktopPurgeRecoveryPolicy {
                interval_ms: 10,
                wait_ms: 1_000,
                allow_resubmit: false,
            },
            &mut hooks,
        )
        .await
        .unwrap();
        assert_eq!(result.status, DesktopPurgeStatus::Unknown);
        assert_eq!(*client.create_calls.lock().unwrap(), 1);
        assert_eq!(*client.describe_calls.lock().unwrap(), 2);
        assert!(
            result
                .diagnostic
                .as_deref()
                .is_some_and(|d| d.contains("submission") || d.contains("no matching"))
        );
        assert!(hooks.saves >= 4);
    }

    #[tokio::test]
    async fn successful_previous_submission_is_not_submitted_again() {
        let client = Client {
            create_calls: Mutex::new(0),
            describe_calls: Mutex::new(0),
            fail_create: false,
        };
        let mut hooks = Hooks {
            now: 1_700_000_000_000,
            saves: 0,
        };
        let previous = DesktopPurgeRecord {
            zone_id: "zone-test".to_string(),
            public_url: "https://example.com/installer.exe".to_string(),
            submitted_at: "2023-11-14T22:13:20.000Z".to_string(),
            job_id: Some("job-1".to_string()),
            status: DesktopPurgeStatus::Processing,
            observed_at: None,
            diagnostic: None,
        };
        // The default fake history has no match, so this exercises the reconciliation path without a write.
        let result = recover_desktop_purge(
            &config(),
            Some(previous),
            &client,
            DesktopPurgeRecoveryPolicy {
                interval_ms: 10,
                wait_ms: 0,
                allow_resubmit: false,
            },
            &mut hooks,
        )
        .await
        .unwrap();
        assert_eq!(result.status, DesktopPurgeStatus::Unknown);
        assert_eq!(*client.create_calls.lock().unwrap(), 0);
    }
}
