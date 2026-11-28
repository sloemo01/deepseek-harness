//! Best-effort operation history appended only after the independent basic report exists.

use std::path::Path;

use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::fs;

/// Read budgets and the complete appended section's UTF-8 byte budget.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationReportLimits {
    pub bytes: usize,
    pub record_bytes: usize,
    pub records: usize,
    pub output_bytes: usize,
}

/// Journal writer facts included in the auxiliary section.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct OperationJournalStatus {
    pub dropped: u64,
    pub failed: u64,
    pub repaired_segments: u64,
    pub queued_bytes: u64,
    pub disabled: bool,
}

/// Narrow operation-history seam owned by another unit. The native integration
/// injects the real reader; tests can supply exact records and facts.
pub trait OperationHistoryReader: Send + Sync {
    fn read(
        &self,
        directory: &Path,
        limits: OperationReportLimits,
    ) -> impl Future<Output = Result<(Value, Vec<Value>), dsh_prelude::anyhow::Error>> + Send + '_;
}

/// Append a bounded summary without rewriting the basic report's bytes.
/// `facts` are the non-record fields returned by operation history.
pub async fn append_operation_report_encoded(
    report_path: &Path,
    facts: Value,
    records: &[Value],
    output_bytes: usize,
    journal: Option<&OperationJournalStatus>,
    cancelled: impl Fn() -> bool,
) -> bool {
    if output_bytes == 0 {
        return false;
    }
    let render_header = |omitted: usize| {
        let mut object = dsh_prelude::serde_json::Map::new();
        object.insert(
            "journal".into(),
            journal.map_or(Value::Null, |status| {
                dsh_prelude::serde_json::json!({
                    "dropped": status.dropped,
                    "failed": status.failed,
                    "repairedSegments": status.repaired_segments,
                    "queuedBytes": status.queued_bytes,
                    "disabled": status.disabled,
                })
            }),
        );
        if let Value::Object(facts) = &facts {
            object.extend(facts.clone());
        }
        object.insert("outputRecordsOmitted".into(), omitted.into());
        format!(
            "\n--- recent plugin operations (context, not proof of cause) ---\n{}",
            {
                let mut encoded =
                    dsh_prelude::serde_json::to_string(&Value::Object(object)).unwrap_or_default();
                encoded.pop();
                encoded
            }
        ) + ",\"records\":["
    };
    const FOOTER: &str =
        "]}\n--- operation history collection complete; consult omission counters above ---\n";
    let mut bytes = (render_header(records.len()) + FOOTER).len();
    if bytes > output_bytes {
        return false;
    }
    let mut encoded_records = Vec::new();
    for record in records {
        dsh_prelude::tokio::task::yield_now().await;
        if cancelled() {
            return false;
        }
        let encoded = dsh_prelude::serde_json::to_string(record).unwrap_or_default();
        let additional = encoded.len() + usize::from(!encoded_records.is_empty());
        if bytes + additional > output_bytes {
            break;
        }
        encoded_records.push(encoded);
        bytes += additional;
    }
    let section =
        render_header(records.len() - encoded_records.len()) + &encoded_records.join(",") + FOOTER;
    dsh_prelude::tokio::task::yield_now().await;
    if cancelled() {
        return false;
    }
    use dsh_prelude::tokio::io::AsyncWriteExt;
    match fs::OpenOptions::new().append(true).open(report_path).await {
        Ok(mut file) => file.write_all(section.as_bytes()).await.is_ok(),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[dsh_prelude::tokio::test]
    async fn truncates_records_to_output_budget() {
        let root = std::env::temp_dir().join(format!("dsh-report-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&root);
        let report = root.join("report.txt");
        std::fs::write(&report, "basic").unwrap();
        let facts = json!({"filesRead":2});
        let records = vec![json!({"n":1}), json!({"long":"x"})];
        assert!(
            append_operation_report_encoded(&report, facts, &records, 500, None, || false).await
        );
        let written = std::fs::read_to_string(&report).unwrap();
        assert!(written.starts_with("basic\n--- recent plugin operations"));
        assert!(written.contains("\"records\""));
        let _ = std::fs::remove_dir_all(root);
    }
}
