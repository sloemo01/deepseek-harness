//! Native Rust File Upload Queue & Validation (`file-upload`).
//!
//! Mirrors `packages/client/file-upload/src`:
//! - Upload item lifecycle (`Queued`, `Uploading`, `Completed`, `Failed`, `Cancelled`).
//! - Byte-size limit and MIME/extension policy validation.
//! - Concurrency-bounded queue scheduler with cancel, retry, and clear-completed.

use std::collections::BTreeMap;

pub const DEFAULT_MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
pub const DEFAULT_MAX_CONCURRENT_UPLOADS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadStatus {
    Queued,
    Uploading { uploaded_bytes: u64 },
    Completed { attachment_id: String },
    Failed { message: String },
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadItem {
    pub id: String,
    pub file_name: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub status: UploadStatus,
}

impl UploadItem {
    pub fn progress_fraction(&self) -> f32 {
        match &self.status {
            UploadStatus::Queued => 0.0,
            UploadStatus::Uploading { uploaded_bytes } => {
                if self.size_bytes == 0 {
                    1.0
                } else {
                    (*uploaded_bytes as f32 / self.size_bytes as f32).clamp(0.0, 1.0)
                }
            }
            UploadStatus::Completed { .. } => 1.0,
            UploadStatus::Failed { .. } | UploadStatus::Cancelled => 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadValidationError {
    EmptyFileName,
    TooLarge { size_bytes: u64, limit_bytes: u64 },
    DisallowedMime(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadPolicy {
    pub max_file_bytes: u64,
    pub max_concurrent: usize,
    pub allowed_mime_prefixes: Vec<String>,
}

impl Default for UploadPolicy {
    fn default() -> Self {
        Self {
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_concurrent: DEFAULT_MAX_CONCURRENT_UPLOADS,
            allowed_mime_prefixes: Vec::new(),
        }
    }
}

impl UploadPolicy {
    pub fn validate(
        &self,
        file_name: &str,
        mime_type: &str,
        size_bytes: u64,
    ) -> Result<(), UploadValidationError> {
        if file_name.trim().is_empty() {
            return Err(UploadValidationError::EmptyFileName);
        }
        if size_bytes > self.max_file_bytes {
            return Err(UploadValidationError::TooLarge {
                size_bytes,
                limit_bytes: self.max_file_bytes,
            });
        }
        if !self.allowed_mime_prefixes.is_empty()
            && !self
                .allowed_mime_prefixes
                .iter()
                .any(|prefix| mime_type.starts_with(prefix))
        {
            return Err(UploadValidationError::DisallowedMime(mime_type.to_string()));
        }
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct FileUploadQueue {
    pub policy: UploadPolicy,
    items: BTreeMap<String, UploadItem>,
    order: Vec<String>,
    next_id: u64,
}

impl FileUploadQueue {
    pub fn with_policy(policy: UploadPolicy) -> Self {
        Self {
            policy,
            items: BTreeMap::new(),
            order: Vec::new(),
            next_id: 0,
        }
    }

    pub fn enqueue(
        &mut self,
        file_name: impl Into<String>,
        mime_type: impl Into<String>,
        size_bytes: u64,
    ) -> Result<String, UploadValidationError> {
        let file_name = file_name.into();
        let mime_type = mime_type.into();
        self.policy.validate(&file_name, &mime_type, size_bytes)?;
        self.next_id += 1;
        let id = format!("upload-{}", self.next_id);
        self.items.insert(
            id.clone(),
            UploadItem {
                id: id.clone(),
                file_name,
                mime_type,
                size_bytes,
                status: UploadStatus::Queued,
            },
        );
        self.order.push(id.clone());
        Ok(id)
    }

    pub fn active_count(&self) -> usize {
        self.items
            .values()
            .filter(|i| matches!(i.status, UploadStatus::Uploading { .. }))
            .count()
    }

    /// Promote queued items up to `policy.max_concurrent` and return their IDs.
    pub fn start_next_batch(&mut self) -> Vec<String> {
        let mut started = Vec::new();
        let slots = self
            .policy
            .max_concurrent
            .saturating_sub(self.active_count());
        if slots == 0 {
            return started;
        }
        for id in &self.order {
            if started.len() >= slots {
                break;
            }
            if let Some(item) = self.items.get_mut(id) {
                if matches!(item.status, UploadStatus::Queued) {
                    item.status = UploadStatus::Uploading { uploaded_bytes: 0 };
                    started.push(id.clone());
                }
            }
        }
        started
    }

    pub fn report_progress(&mut self, id: &str, uploaded_bytes: u64) {
        if let Some(item) = self.items.get_mut(id) {
            if matches!(item.status, UploadStatus::Uploading { .. }) {
                item.status = UploadStatus::Uploading {
                    uploaded_bytes: uploaded_bytes.min(item.size_bytes),
                };
            }
        }
    }

    pub fn mark_completed(&mut self, id: &str, attachment_id: impl Into<String>) {
        if let Some(item) = self.items.get_mut(id) {
            item.status = UploadStatus::Completed {
                attachment_id: attachment_id.into(),
            };
        }
    }

    pub fn mark_failed(&mut self, id: &str, message: impl Into<String>) {
        if let Some(item) = self.items.get_mut(id) {
            item.status = UploadStatus::Failed {
                message: message.into(),
            };
        }
    }

    pub fn cancel(&mut self, id: &str) -> bool {
        if let Some(item) = self.items.get_mut(id) {
            if matches!(
                item.status,
                UploadStatus::Queued | UploadStatus::Uploading { .. }
            ) {
                item.status = UploadStatus::Cancelled;
                return true;
            }
        }
        false
    }

    pub fn retry(&mut self, id: &str) -> bool {
        if let Some(item) = self.items.get_mut(id) {
            if matches!(
                item.status,
                UploadStatus::Failed { .. } | UploadStatus::Cancelled
            ) {
                item.status = UploadStatus::Queued;
                return true;
            }
        }
        false
    }

    pub fn clear_finished(&mut self) {
        self.order.retain(|id| {
            let keep = self
                .items
                .get(id)
                .map(|i| {
                    matches!(
                        i.status,
                        UploadStatus::Queued | UploadStatus::Uploading { .. }
                    )
                })
                .unwrap_or(false);
            if !keep {
                self.items.remove(id);
            }
            keep
        });
    }

    pub fn items(&self) -> Vec<&UploadItem> {
        self.order
            .iter()
            .filter_map(|id| self.items.get(id))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_policy_concurrency_and_retry() {
        let mut q = FileUploadQueue::with_policy(UploadPolicy {
            max_file_bytes: 1024,
            max_concurrent: 1,
            allowed_mime_prefixes: vec!["text/".into(), "image/".into()],
        });

        assert!(matches!(
            q.enqueue("big.txt", "text/plain", 2048),
            Err(UploadValidationError::TooLarge { .. })
        ));
        assert!(matches!(
            q.enqueue("bin.exe", "application/octet-stream", 10),
            Err(UploadValidationError::DisallowedMime(_))
        ));

        let a = q.enqueue("a.txt", "text/plain", 100).unwrap();
        let b = q.enqueue("b.png", "image/png", 200).unwrap();
        assert_eq!(q.start_next_batch(), vec![a.clone()]);
        q.report_progress(&a, 50);
        assert!((q.items()[0].progress_fraction() - 0.5).abs() < 1e-6);

        q.mark_failed(&a, "network");
        assert_eq!(q.start_next_batch(), vec![b.clone()]);
        assert!(q.retry(&a));
        q.mark_completed(&b, "att-1");
        assert_eq!(q.start_next_batch(), vec![a]);
    }
}
