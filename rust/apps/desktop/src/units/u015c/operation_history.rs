//! Bounded, cancellable reads of Desktop-owned plugin operation history.

use std::path::{Path, PathBuf};

use dsh_prelude::tokio::{self, fs::File, io::AsyncReadExt};

use super::{
    login_shell_environment::LoginShellCancellation,
    operation_record::{PluginOperationRecord, parse_plugin_operation_record},
};

const WINDOWS_OPEN_RETRY_INITIAL_MS: u64 = 10;
const WINDOWS_OPEN_RETRY_MAX_MS: u64 = 40;
const WINDOWS_OPEN_RETRY_LIMIT: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationHistoryReadLimits {
    pub bytes: usize,
    pub record_bytes: usize,
    pub records: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OperationHistoryReadResult {
    pub records: Vec<PluginOperationRecord>,
    pub bytes_read: usize,
    pub files_read: usize,
    pub truncated: bool,
    pub invalid_records: usize,
    pub unavailable_files: usize,
    pub cancelled: bool,
}

fn file_identity(metadata: &std::fs::Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        return format!("{}:{}", metadata.dev(), metadata.ino());
    }
    #[cfg(not(unix))]
    {
        // Rust portable metadata exposes no Windows file index. Native Windows integration must
        // supply a dev/ino-equivalent implementation; using the path would break hard-link
        // deduplication, so zeroes are reserved to non-Unix scaffold builds only.
        format!("0:0:{}", metadata.len())
    }
}

fn transient_windows_open_error(error: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        // EACCES/EBUSY/EPERM surface as sharing/permission raw errors on Windows.
        return matches!(error.raw_os_error(), Some(5 | 32 | 13));
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        false
    }
}

async fn open_segment(
    filename: &Path,
    signal: Option<&LoginShellCancellation>,
) -> std::io::Result<File> {
    let mut delay = WINDOWS_OPEN_RETRY_INITIAL_MS;
    for retries in 0.. {
        match File::open(filename).await {
            Ok(file) => return Ok(file),
            Err(error) => {
                if !transient_windows_open_error(&error)
                    || retries >= WINDOWS_OPEN_RETRY_LIMIT
                    || signal.is_some_and(LoginShellCancellation::is_aborted)
                {
                    return Err(error);
                }
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                if signal.is_some_and(LoginShellCancellation::is_aborted) {
                    return Err(error);
                }
                delay = (delay * 2).min(WINDOWS_OPEN_RETRY_MAX_MS);
            }
        }
    }
    unreachable!()
}

fn validate_limits(limits: OperationHistoryReadLimits) -> Result<(), String> {
    if limits.bytes == 0 || limits.record_bytes == 0 || limits.records == 0 {
        return Err("Operation history budgets must be positive safe integers".to_string());
    }
    Ok(())
}

/// Read only bounded tails of the two owned history files, newest segment first.
/// Filesystem failures never reject the collection; omissions are explicit in the result.
pub async fn read_operation_history(
    directory: impl AsRef<Path>,
    limits: OperationHistoryReadLimits,
    signal: Option<&LoginShellCancellation>,
) -> Result<OperationHistoryReadResult, String> {
    validate_limits(limits)?;
    tokio::task::yield_now().await;
    let cancelled = || signal.is_some_and(LoginShellCancellation::is_aborted);
    let mut records = Vec::new();
    let mut bytes_read = 0usize;
    let mut files_read = 0usize;
    let mut last_read_identity: Option<String> = None;
    let mut truncated = false;
    let mut invalid_records = 0usize;
    let mut unavailable_files = 0usize;

    for name in ["operations.jsonl", "operations.previous.jsonl"] {
        if cancelled() {
            break;
        }
        let path: PathBuf = directory.as_ref().join(name);
        let result: Result<(), ()> = async {
            let mut handle = match open_segment(&path, signal).await {
                Ok(handle) => handle,
                Err(error) => {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        unavailable_files += 1;
                    }
                    return Err(());
                }
            };
            if cancelled() {
                return Err(());
            }
            let metadata = match handle.metadata().await {
                Ok(metadata) => metadata,
                Err(_) => {
                    unavailable_files += 1;
                    return Err(());
                }
            };
            if cancelled() {
                return Err(());
            }
            if !metadata.is_file() {
                unavailable_files += 1;
                return Err(());
            }
            let identity = file_identity(&metadata);
            let size = metadata.len() as usize;
            if last_read_identity.as_deref() == Some(identity.as_str()) {
                truncated = true;
                return Err(());
            }
            if size > 0 && (bytes_read >= limits.bytes || records.len() >= limits.records) {
                truncated = true;
                return Err(());
            }
            let read_length = size.min(limits.bytes.saturating_sub(bytes_read));
            let read_start = size - read_length;
            let mut buffer = vec![0u8; read_length];
            let mut read_offset = 0usize;
            while read_offset < read_length && !cancelled() {
                use tokio::io::{AsyncSeekExt, SeekFrom};
                if handle
                    .seek(SeekFrom::Start((read_start + read_offset) as u64))
                    .await
                    .is_err()
                {
                    unavailable_files += 1;
                    return Err(());
                }
                let amount = (16 * 1024).min(read_length - read_offset);
                match handle
                    .read(&mut buffer[read_offset..read_offset + amount])
                    .await
                {
                    Ok(0) => break,
                    Ok(count) => {
                        bytes_read += count;
                        read_offset += count;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        unavailable_files += 1;
                        return Err(());
                    }
                }
            }
            if read_offset > 0 {
                files_read += 1;
                last_read_identity = Some(identity);
            }
            if cancelled() {
                return Err(());
            }
            truncated |= read_start > 0 || read_offset < read_length;
            if read_offset == 0 {
                return Ok(());
            }
            let body = &buffer[..read_offset];
            let mut line_end = body
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map(|index| index as isize)
                .unwrap_or(-1);
            if line_end != read_offset as isize - 1 {
                truncated = true;
            }
            while line_end >= 0 && records.len() < limits.records && !cancelled() {
                tokio::task::yield_now().await;
                if cancelled() {
                    break;
                }
                let end = line_end as usize;
                let previous_line_end = if end == 0 {
                    -1
                } else {
                    body[..end]
                        .iter()
                        .rposition(|byte| *byte == b'\n')
                        .map(|index| index as isize)
                        .unwrap_or(-1)
                };
                if previous_line_end < 0 && read_start > 0 {
                    truncated = true;
                    break;
                }
                let start = (previous_line_end + 1) as usize;
                let record_bytes = end - start;
                if record_bytes > limits.record_bytes {
                    invalid_records += 1;
                } else if record_bytes > 0 {
                    let parsed = std::str::from_utf8(&body[start..end])
                        .ok()
                        .and_then(|line| {
                            dsh_prelude::serde_json::from_str::<dsh_prelude::serde_json::Value>(
                                line,
                            )
                            .ok()
                        })
                        .and_then(|value| parse_plugin_operation_record(&value));
                    match parsed {
                        Some(record) => records.push(record),
                        None => invalid_records += 1,
                    }
                }
                line_end = previous_line_end;
            }
            if line_end >= 0 {
                truncated = true;
            }
            Ok(())
        }
        .await;
        let _ = result;
    }

    Ok(OperationHistoryReadResult {
        records,
        bytes_read,
        files_read,
        truncated,
        invalid_records,
        unavailable_files,
        cancelled: cancelled(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn record_line(id: &str) -> String {
        json!({
            "runId":"123e4567-e89b-42d3-a456-426614174000",
            "operation":{
                "phase":"started",
                "id":id,
                "time":"2026-09-22T10:30:00.123Z",
                "reason":"install",
                "target":null,
                "stage":"install"
            },
            "transportDropped":0
        })
        .to_string()
            + "\n"
    }

    #[tokio::test]
    async fn reads_newest_records_first_with_budget_facts() {
        let root = std::env::temp_dir().join(format!("dsh-history-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let first = record_line("123e4567-e89b-42d3-a456-426614174001");
        let second = record_line("123e4567-e89b-42d3-a456-426614174002");
        std::fs::write(root.join("operations.jsonl"), format!("{first}{second}")).unwrap();
        let result = read_operation_history(
            &root,
            OperationHistoryReadLimits {
                bytes: 10_000,
                record_bytes: 10_000,
                records: 10,
            },
            None,
        )
        .await
        .unwrap();
        assert_eq!(result.records.len(), 2);
        assert_eq!(result.files_read, 1);
        assert!(!result.truncated);
        assert_eq!(result.invalid_records, 0);
        assert_eq!(
            result.records[0].operation.fields().id.to_string(),
            "123e4567-e89b-42d3-a456-426614174002"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn missing_files_are_not_unavailable() {
        let root = std::env::temp_dir().join(format!("dsh-history-missing-{}", std::process::id()));
        let result = read_operation_history(
            &root,
            OperationHistoryReadLimits {
                bytes: 1,
                record_bytes: 1,
                records: 1,
            },
            None,
        )
        .await
        .unwrap();
        assert_eq!(result.unavailable_files, 0);
        assert_eq!(result.files_read, 0);
    }
}
