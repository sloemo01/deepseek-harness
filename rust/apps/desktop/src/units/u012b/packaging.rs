//! Credential-redacting packaging journals and phase accounting.

use super::common::*;
use dsh_prelude::{
    anyhow::anyhow,
    serde::{Deserialize, Serialize},
    serde_json,
};
use std::{fs, path::Path, time::Instant};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PackagingJournalEvent {
    #[serde(flatten)]
    pub value: serde_json::Map<String, serde_json::Value>,
}

pub fn record_packaging_event(directory: impl AsRef<Path>, event: serde_json::Value) -> Result<()> {
    let directory = directory.as_ref();
    fs::create_dir_all(directory)?;
    let mut event = event;
    if let Some(object) = event.as_object_mut() {
        object.insert(
            "time".to_owned(),
            serde_json::Value::String(
                dsh_prelude::chrono::Utc::now()
                    .to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true),
            ),
        );
    }
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("events.jsonl"))?;
    file.write_all(serde_json::to_string(&event)?.as_bytes())?;
    file.write_all(b"\n")?;
    file.flush()?;
    Ok(())
}

pub fn fail_packaging_run(directory: impl AsRef<Path>, code: &str) -> Result<()> {
    let path = directory.as_ref().join("fatal.json");
    if !path.exists() {
        write_exclusive_sync(
            path,
            &format!(
                "{}\n",
                serde_json::to_string_pretty(&serde_json::json!({
                    "code": code,
                    "time": dsh_prelude::chrono::Utc::now().to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true),
                }))?
            ),
            Some(0o600),
        )?;
    }
    Ok(())
}

pub fn redacted_output(text: &str, secrets: &[impl AsRef<str>]) -> String {
    redact(text, secrets)
}

pub fn packaging_error_details(
    error: &dsh_prelude::anyhow::Error,
    secrets: &[impl AsRef<str>],
) -> String {
    let mut message = format!("{error:?}");
    for cause in error.chain().skip(1) {
        if !message.contains(&cause.to_string()) {
            message.push('\n');
            message.push_str(&cause.to_string());
        }
    }
    redact(&message, secrets)
}

pub async fn packaging_step<T, F, Fut>(
    directory: Option<&Path>,
    stage: &str,
    action: F,
    secrets: &[impl AsRef<str>],
) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let Some(directory) = directory else {
        return action().await;
    };
    let stage_id = dsh_prelude::uuid::Uuid::new_v4().to_string();
    let started = Instant::now();
    record_packaging_event(
        directory,
        serde_json::json!({"type":"stage-start","stage":stage,"stageId":stage_id}),
    )
    .map_err(|error| anyhow!(error.to_string()))?;
    match action().await {
        Ok(result) => {
            record_packaging_event(
                directory,
                serde_json::json!({
                    "type":"stage-end","stage":stage,"stageId":stage_id,
                    "elapsedMs":started.elapsed().as_secs_f64()*1000.0,"success":true,
                }),
            )
            .map_err(|error| anyhow!(error.to_string()))?;
            Ok(result)
        }
        Err(error) => {
            let redacted = redact(&error.to_string(), secrets);
            record_packaging_event(
                directory,
                serde_json::json!({
                    "type":"stage-end","stage":stage,"stageId":stage_id,
                    "elapsedMs":started.elapsed().as_secs_f64()*1000.0,"success":false,"error":redacted,
                }),
            )
            .map_err(|journal| anyhow!(journal.to_string()))?;
            Err(error)
        }
    }
}
