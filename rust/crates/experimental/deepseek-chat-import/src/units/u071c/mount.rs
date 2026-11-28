//! Native composition-facing import operation behavior from `mount.ts`.

use std::sync::Arc;

use super::model::{
    DeepseekChatImportOutcome, ImportFileData, outcome_from_upload_answer, preflight_rejection,
    unknown_outcome,
};
use super::upload::{UploadCancellation, UploadProgress, upload_archive_bytes};
use super::wire::DeepseekChatImportLimits;

/// Services the browser half reads, in declaration order.
pub const INJECT: [&str; 4] = ["remote", "slots", "locale", "sessions"];
/// Sidebar slot occupied by the import action layer.
pub const SIDEBAR_SESSION_ACTION_SLOT: &str = "sidebar.session.action";
/// Stable registration id inside that slot.
pub const IMPORT_REGISTRATION_ID: &str = "deepseek-chat-import";

/// Host capabilities the import operation needs. A real composition implements
/// this over the generated Remote namespace and Session controller; keeping the
/// seam narrow preserves the mount closure's behavior without exposing the whole context.
#[dsh_prelude::async_trait]
pub trait ImportEnvironment {
    /// Read `deepseekChatImport/limits`; the error text is the Remote diagnostic.
    async fn limits(
        &self,
        cancellation: UploadCancellation,
    ) -> Result<DeepseekChatImportLimits, String>;
    /// Refresh the Session list after every attempt, including partial failure
    /// and cancellation. The import outcome wins when this refresh fails.
    async fn refresh_sessions(&self) -> Result<(), String>;
}

/// Execute the injected `importArchive` callback exactly as the browser mount
/// closure does: fetch limits, pre-check the byte bound, upload, reduce the
/// answer, and always refresh Sessions afterwards. A refresh failure is logged
/// but never replaces the import outcome.
pub async fn import_archive_with_environment<E, F>(
    environment: &E,
    base_url: &str,
    file: ImportFileData,
    workspace_id: &str,
    on_progress: F,
    cancellation: UploadCancellation,
) -> DeepseekChatImportOutcome
where
    E: ImportEnvironment + Sync,
    F: Fn(UploadProgress) + Send + Sync + 'static,
{
    let outcome = async {
        let limits = match environment.limits(cancellation.clone()).await {
            Ok(limits) => limits,
            Err(message) => return unknown_outcome(message),
        };
        let size = file.bytes.len() as u64;
        if let Some(rejection) = preflight_rejection(size, limits.max_upload_bytes) {
            return rejection;
        }
        let answer = upload_archive_bytes(
            base_url,
            Arc::clone(&file.bytes),
            workspace_id,
            on_progress,
            cancellation,
        )
        .await;
        outcome_from_upload_answer(answer)
    }
    .await;

    if let Err(error) = environment.refresh_sessions().await {
        dsh_prelude::tracing::warn!(
            error = %error,
            "deepseek-chat-import: session list refresh failed"
        );
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u071c::model::ImportOutcomeReason;

    struct RefreshOnlyEnvironment {
        refreshed: std::sync::Mutex<bool>,
    }

    #[dsh_prelude::async_trait]
    impl ImportEnvironment for RefreshOnlyEnvironment {
        async fn limits(&self, _: UploadCancellation) -> Result<DeepseekChatImportLimits, String> {
            Ok(DeepseekChatImportLimits {
                max_upload_bytes: 1,
            })
        }

        async fn refresh_sessions(&self) -> Result<(), String> {
            *self.refreshed.lock().unwrap() = true;
            Ok(())
        }
    }

    #[test]
    fn composition_metadata_matches_the_browser_plugin() {
        assert_eq!(INJECT, ["remote", "slots", "locale", "sessions"]);
        assert_eq!(SIDEBAR_SESSION_ACTION_SLOT, "sidebar.session.action");
        assert_eq!(IMPORT_REGISTRATION_ID, "deepseek-chat-import");
    }

    #[test]
    fn preflight_still_refreshes_sessions() {
        let environment = RefreshOnlyEnvironment {
            refreshed: std::sync::Mutex::new(false),
        };
        let outcome = dsh_prelude::futures::executor::block_on(import_archive_with_environment(
            &environment,
            "http://localhost/",
            ImportFileData {
                name: "export.zip".into(),
                bytes: Arc::new(vec![0, 1]),
            },
            "workspace",
            |_| {},
            UploadCancellation::default(),
        ));
        assert!(matches!(
            outcome,
            DeepseekChatImportOutcome::Err {
                reason: ImportOutcomeReason::TooLarge,
                ..
            }
        ));
        assert!(*environment.refreshed.lock().unwrap());
    }
}
