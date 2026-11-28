use dsh_prelude::anyhow::Result;
use dsh_prelude::async_trait;
use dsh_prelude::chrono::{TimeZone, Utc};
use dsh_prelude::serde_json::{Value, json};
use hmac::{Hmac, Mac as _};
use sha2::Digest as _;

use crate::units::u017a::failure::CodedOperationError;
use crate::units::u017a::hash::hex_encode;
use crate::units::u017a::purge::{
    CreatePurgeTaskRequest, CreatePurgeTaskResponse, DescribePurgeTasksRequest,
    DescribePurgeTasksResponse, DesktopPurgeRecoveryClient, PurgeTask,
};
use crate::units::u017a::types::DesktopCosCredentials;

type HmacSha256 = Hmac<sha2::Sha256>;

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac =
        <HmacSha256 as hmac::Mac>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hash = sha2::Sha256::new();
    hash.update(data);
    hex_encode(&hash.finalize())
}

/// Native TencentCloud EdgeOne client for the exact two purge APIs used by publication.
pub struct TencentTeoClient {
    credentials: DesktopCosCredentials,
    endpoint: String,
    client: reqwest::Client,
    timeout_seconds: u64,
}

impl TencentTeoClient {
    pub fn new(credentials: DesktopCosCredentials) -> Self {
        Self {
            credentials,
            endpoint: "https://teo.tencentcloudapi.com".to_string(),
            client: reqwest::Client::new(),
            timeout_seconds: 30,
        }
    }

    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self
    }

    fn signed_request(
        &self,
        action: &str,
        payload: &str,
        timestamp: u64,
    ) -> Result<(String, String)> {
        let host = url::Url::parse(&self.endpoint)?
            .host_str()
            .ok_or_else(|| CodedOperationError::new("operation-failed"))?
            .to_string();
        let content_type = "application/json; charset=utf-8";
        let canonical_headers = format!(
            "content-type:{content_type}\nhost:{host}\nx-tc-action:{}\n",
            action.to_ascii_lowercase()
        );
        let signed_headers = "content-type;host;x-tc-action";
        let canonical_request = format!(
            "POST\n/\n\n{canonical_headers}\n{signed_headers}\n{}",
            sha256_hex(payload.as_bytes())
        );
        let date = Utc
            .timestamp_millis_opt((timestamp * 1000) as i64)
            .single()
            .unwrap_or_else(Utc::now)
            .format("%Y-%m-%d")
            .to_string();
        let credential_scope = format!("{date}/teo/tc3_request");
        let string_to_sign = format!(
            "TC3-HMAC-SHA256\n{timestamp}\n{credential_scope}\n{}",
            sha256_hex(canonical_request.as_bytes())
        );
        let secret_date = hmac(
            format!("TC3{}", self.credentials.secret_key).as_bytes(),
            date.as_bytes(),
        );
        let secret_service = hmac(&secret_date, b"teo");
        let secret_signing = hmac(&secret_service, b"tc3_request");
        let signature = hex_encode(&hmac(&secret_signing, string_to_sign.as_bytes()));
        let authorization = format!(
            "TC3-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
            self.credentials.secret_id, credential_scope, signed_headers, signature
        );
        Ok((authorization, host))
    }

    async fn call(&self, action: &str, payload: Value) -> Result<Value> {
        let body = dsh_prelude::serde_json::to_string(&payload)?;
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let (authorization, _host) = self.signed_request(action, &body, timestamp)?;
        let response = self
            .client
            .post(&self.endpoint)
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/json; charset=utf-8",
            )
            .header("X-TC-Action", action)
            .header("X-TC-Version", "2022-09-01")
            .header("X-TC-Timestamp", timestamp.to_string())
            .header(reqwest::header::AUTHORIZATION, authorization)
            .timeout(std::time::Duration::from_secs(self.timeout_seconds))
            .body(body)
            .send()
            .await
            .map_err(|error| {
                CodedOperationError::new(if error.is_timeout() {
                    "TimeoutError"
                } else {
                    "ECONNRESET"
                })
            })?;
        let status = response.status();
        let value: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success()
            || value
                .get("Response")
                .and_then(|response| response.get("Error"))
                .is_some()
        {
            let error = value
                .get("Response")
                .and_then(|response| response.get("Error"));
            let code = error
                .and_then(|error| error.get("Code"))
                .and_then(Value::as_str)
                .unwrap_or("operation-failed");
            let mut coded = CodedOperationError::new(code).with_status(status.as_u16());
            if let Some(request_id) = value
                .get("Response")
                .and_then(|response| response.get("RequestId"))
                .and_then(Value::as_str)
            {
                coded = coded.with_request_id(request_id);
            }
            return Err(coded.into());
        }
        Ok(value.get("Response").cloned().unwrap_or(Value::Null))
    }
}

fn optional_string(value: &Value, name: &str) -> Option<String> {
    value.get(name).and_then(Value::as_str).map(str::to_string)
}

#[async_trait]
impl DesktopPurgeRecoveryClient for TencentTeoClient {
    async fn create_purge_task(
        &self,
        request: CreatePurgeTaskRequest,
    ) -> Result<CreatePurgeTaskResponse> {
        let response = self
            .call(
                "CreatePurgeTask",
                json!({ "ZoneId": request.zone_id, "Type": request.task_type, "Targets": request.targets }),
            )
            .await?;
        Ok(CreatePurgeTaskResponse {
            job_id: optional_string(&response, "JobId"),
            failed_list: response
                .get("FailedList")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        })
    }

    async fn describe_purge_tasks(
        &self,
        request: DescribePurgeTasksRequest,
    ) -> Result<DescribePurgeTasksResponse> {
        let mut payload =
            json!({ "ZoneId": request.zone_id, "Limit": request.limit, "Offset": request.offset });
        if !request.filters.is_empty() {
            payload["Filters"] = Value::Array(
                request
                    .filters
                    .iter()
                    .map(|filter| json!({ "Name": filter.name, "Values": filter.values }))
                    .collect(),
            );
        }
        if let Some(start) = request.start_time {
            payload["StartTime"] = Value::String(start);
        }
        if let Some(end) = request.end_time {
            payload["EndTime"] = Value::String(end);
        }
        let response = self.call("DescribePurgeTasks", payload).await?;
        let tasks = response
            .get("Tasks")
            .and_then(Value::as_array)
            .map(|tasks| {
                tasks
                    .iter()
                    .map(|task| PurgeTask {
                        job_id: optional_string(task, "JobId"),
                        status: optional_string(task, "Status"),
                        target: optional_string(task, "Target"),
                        task_type: optional_string(task, "Type"),
                        create_time: optional_string(task, "CreateTime"),
                    })
                    .collect()
            });
        Ok(DescribePurgeTasksResponse {
            tasks,
            total_count: response.get("TotalCount").and_then(Value::as_u64),
        })
    }
}
