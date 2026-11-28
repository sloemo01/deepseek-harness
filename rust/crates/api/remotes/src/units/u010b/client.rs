//! Platform-neutral Client assembly of generated Host Remote contributions.
//!
//! The TypeScript oracle is mostly a type projection. Its runtime behavior is
//! precise and small: mount the selected contributions in one explicit order,
//! roll already-mounted contributions back in reverse order on failure, and
//! dispose in reverse order. Rust contribution implementations belong to their
//! owning migration lanes; this module defines only the type-erased seat they
//! implement and preserves the assembly semantics here.

use async_trait::async_trait;
use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// Required service named by the oracle's `inject = ['remote']`.
pub const INJECT: &[&str] = &["remote"];

/// Type-erased generated Remote contribution supplied by an owner crate.
///
/// Implementations should retain their generated typed definition internally;
/// `key` is the stable module specifier listed in
/// [`CLIENT_REMOTE_SELECTION`], allowing the assembly to enforce the oracle's
/// explicit selection without depending on every lane at once.
pub trait RemoteContribution: Any + Send + Sync {
    /// Stable selection key, normally the TypeScript `<package>/remote` specifier.
    fn key(&self) -> &'static str;

    /// Typed downcasting seat for the Client Remote registry that owns `$mount`.
    fn as_any(&self) -> &dyn Any;
}

/// Future of one asynchronous disposer.
pub type DisposerFuture = Pin<Box<dyn Future<Output = Result<(), RemoteAssemblyError>> + Send>>;
/// One-shot asynchronous Remote contribution disposer.
pub type BoxedRemoteDisposer = Box<dyn FnOnce() -> DisposerFuture + Send>;

/// Client Remote registry capability consumed by the assembly (`ctx.remote.$mount`).
#[async_trait]
pub trait ClientRemoteMount: Send + Sync {
    /// Mount one generated contribution and return its asynchronous disposer.
    async fn mount(
        &self,
        contribution: Arc<dyn RemoteContribution>,
    ) -> Result<BoxedRemoteDisposer, RemoteAssemblyError>;
}

/// Assembly failure. Mount and dispose failures created by owner crates are
/// propagated unchanged; this type merely gives those failures a common native
/// representation because JavaScript's arbitrary thrown values are not a Rust
/// boundary type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteAssemblyError {
    /// Correction-oriented diagnostic.
    pub message: String,
    /// Contribution selection key when one is known.
    pub contribution: Option<&'static str>,
}

impl RemoteAssemblyError {
    /// Construct an assembly failure.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            contribution: None,
        }
    }

    /// Construct an assembly failure attributed to one selected contribution.
    pub fn for_contribution(contribution: &'static str, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            contribution: Some(contribution),
        }
    }
}

impl fmt::Display for RemoteAssemblyError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.message)
    }
}

impl std::error::Error for RemoteAssemblyError {}

/// One generated contribution explicitly selected by the Client assembly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RemoteContributionSelection {
    /// TypeScript module specifier whose default export the oracle mounts.
    pub module: &'static str,
    /// Local import name used by the oracle, retained for diagnostics and generated bindings.
    pub export_name: &'static str,
}

const fn contribution(
    module: &'static str,
    export_name: &'static str,
) -> RemoteContributionSelection {
    RemoteContributionSelection {
        module,
        export_name,
    }
}

/// Explicit mount order of `packages/api/remotes/src/client/index.ts`.
pub static CLIENT_REMOTE_SELECTION: &[RemoteContributionSelection] = &[
    contribution(
        "@deepseek-ai/dsh-client-product-analytics/remote",
        "productAnalyticsRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-agent-preset-registry/remote",
        "agentPresetsRemote",
    ),
    contribution("@deepseek-ai/dsh-commands/remote", "commandsRemote"),
    contribution("@deepseek-ai/dsh-agent-team/remote", "agentTeamsRemote"),
    contribution(
        "@deepseek-ai/dsh-api-settings-controller/remote",
        "settingsControllerRemote",
    ),
    contribution("@deepseek-ai/dsh-deepseek-account/remote", "accountRemote"),
    contribution("@deepseek-ai/dsh-goal/remote", "goalsRemote"),
    contribution("@deepseek-ai/dsh-llm/remote", "llmRemote"),
    contribution(
        "@deepseek-ai/dsh-cordis-host-runner/remote",
        "dynamicRemote",
    ),
    contribution("@deepseek-ai/dsh-schedule/remote", "scheduleRemote"),
    contribution(
        "@deepseek-ai/dsh-host-plugin-inventory/remote",
        "pluginInventoryRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-plugin-manager/remote",
        "pluginManagerRemote",
    ),
    contribution("@deepseek-ai/dsh-mcp-manager/remote", "mcpManagerRemote"),
    contribution(
        "@deepseek-ai/dsh-plugin-market/remote",
        "pluginMarketRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-client-ui-plugin-manager/remote",
        "pluginRegistryProbeRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-client-ui-connector-account/remote",
        "connectorAccountsRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-client-ui-trajectory/remote",
        "toolResultsRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-message-feedback/remote",
        "messageFeedbackRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-command-feedback/remote",
        "sessionFeedbackRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-client-file-upload/remote",
        "fileUploadsRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-session-reference/remote",
        "sessionReferencesRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-permission-presets/remote",
        "permissionPresetsRemote",
    ),
    contribution("@deepseek-ai/dsh-subagent/remote", "subagentsRemote"),
    contribution(
        "@deepseek-ai/dsh-api-session-controller/remote",
        "sessionRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-client-ui-session-status/remote",
        "sessionStatusRemote",
    ),
    contribution("@deepseek-ai/dsh-api-job-controller/remote", "jobRemote"),
    contribution(
        "@deepseek-ai/dsh-api-workspace-controller/remote",
        "workspaceRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-api-workspace-files/remote",
        "workspaceFilesRemote",
    ),
    contribution(
        "@deepseek-ai/dsh-api-terminal-controller/remote",
        "terminalRemote",
    ),
    contribution("@deepseek-ai/dsh-office-kit/remote", "officeKitRemote"),
    contribution(
        "@deepseek-ai/dsh-user-questions/remote",
        "userQuestionsRemote",
    ),
    contribution("@deepseek-ai/dsh-web/remote", "webRemote"),
    contribution("@deepseek-ai/dsh-action-cards/remote", "actionCardsRemote"),
    contribution(
        "@deepseek-ai/dsh-plugin-recommendations/remote",
        "pluginRecommendationsRemote",
    ),
];

/// Resolve the explicitly selected contributions from owner-supplied implementations.
///
/// A missing selection is a loud composition error, the native analogue of the
/// oracle's static import failing during application assembly. Duplicates are
/// rejected rather than silently choosing a different implementation.
pub fn select_contributions(
    available: impl IntoIterator<Item = Arc<dyn RemoteContribution>>,
) -> Result<Vec<Arc<dyn RemoteContribution>>, RemoteAssemblyError> {
    let mut by_key = HashMap::<&'static str, Arc<dyn RemoteContribution>>::new();
    for contribution in available {
        let key = contribution.key();
        if by_key.insert(key, contribution).is_some() {
            return Err(RemoteAssemblyError::for_contribution(
                key,
                format!("duplicate Client Remote contribution {key}"),
            ));
        }
    }
    CLIENT_REMOTE_SELECTION
        .iter()
        .map(|selection| {
            by_key.remove(selection.module).ok_or_else(|| {
                RemoteAssemblyError::for_contribution(
                    selection.module,
                    format!(
                        "missing Client Remote contribution {} ({})",
                        selection.export_name, selection.module
                    ),
                )
            })
        })
        .collect()
}

async fn dispose_reverse(
    mut disposers: Vec<BoxedRemoteDisposer>,
) -> Result<(), RemoteAssemblyError> {
    while let Some(dispose) = disposers.pop() {
        dispose().await?;
    }
    Ok(())
}

/// Mount contributions in the supplied order with the oracle's reverse-order
/// failure rollback and final disposal semantics.
pub async fn mount_ordered(
    remote: &dyn ClientRemoteMount,
    contributions: Vec<Arc<dyn RemoteContribution>>,
) -> Result<BoxedRemoteDisposer, RemoteAssemblyError> {
    let mut disposers: Vec<BoxedRemoteDisposer> = Vec::new();
    for contribution in contributions {
        match remote.mount(contribution).await {
            Ok(dispose) => disposers.push(dispose),
            Err(error) => {
                // Exactly like the oracle's catch block, a rollback failure
                // replaces the original mount failure and stops the rollback.
                dispose_reverse(disposers).await?;
                return Err(error);
            }
        }
    }
    Ok(Box::new(move || -> DisposerFuture {
        Box::pin(async move { dispose_reverse(disposers).await })
    }))
}

/// Mount every Host capability explicitly selected for this Client assembly.
pub async fn apply_client_assembly(
    remote: &dyn ClientRemoteMount,
    available: impl IntoIterator<Item = Arc<dyn RemoteContribution>>,
) -> Result<BoxedRemoteDisposer, RemoteAssemblyError> {
    mount_ordered(remote, select_contributions(available)?).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct TestContribution(&'static str);
    impl RemoteContribution for TestContribution {
        fn key(&self) -> &'static str {
            self.0
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    struct TestRemote {
        log: Arc<Mutex<Vec<&'static str>>>,
        fail_at: Option<&'static str>,
    }

    #[async_trait]
    impl ClientRemoteMount for TestRemote {
        async fn mount(
            &self,
            contribution: Arc<dyn RemoteContribution>,
        ) -> Result<BoxedRemoteDisposer, RemoteAssemblyError> {
            let key = contribution.key();
            if self.fail_at == Some(key) {
                return Err(RemoteAssemblyError::for_contribution(key, "mount failed"));
            }
            self.log.lock().unwrap().push(key);
            let log = self.log.clone();
            Ok(Box::new(move || -> DisposerFuture {
                Box::pin(async move {
                    log.lock().unwrap().push(key);
                    Ok(())
                })
            }))
        }
    }

    fn all_contributions() -> Vec<Arc<dyn RemoteContribution>> {
        CLIENT_REMOTE_SELECTION
            .iter()
            .map(|selection| {
                Arc::new(TestContribution(selection.module)) as Arc<dyn RemoteContribution>
            })
            .collect()
    }

    #[tokio::test]
    async fn assembly_mounts_and_disposes_in_exact_orders() {
        assert_eq!(CLIENT_REMOTE_SELECTION.len(), 34);
        let log = Arc::new(Mutex::new(Vec::new()));
        let remote = TestRemote {
            log: log.clone(),
            fail_at: None,
        };
        let dispose = apply_client_assembly(&remote, all_contributions())
            .await
            .unwrap();
        let mounted = CLIENT_REMOTE_SELECTION
            .iter()
            .map(|selection| selection.module)
            .collect::<Vec<_>>();
        assert_eq!(log.lock().unwrap().as_slice(), mounted.as_slice());
        dispose().await.unwrap();
        let mut expected = mounted.clone();
        expected.extend(mounted.iter().rev().copied());
        assert_eq!(log.lock().unwrap().as_slice(), expected.as_slice());
    }

    #[tokio::test]
    async fn mount_failure_rolls_back_reverse_and_propagates_original() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let remote = TestRemote {
            log: log.clone(),
            fail_at: Some(CLIENT_REMOTE_SELECTION[2].module),
        };
        let error = match apply_client_assembly(&remote, all_contributions()).await {
            Err(error) => error,
            Ok(_) => panic!("mount failure must propagate"),
        };
        assert_eq!(error.message, "mount failed");
        assert_eq!(
            log.lock().unwrap().as_slice(),
            &[
                CLIENT_REMOTE_SELECTION[0].module,
                CLIENT_REMOTE_SELECTION[1].module,
                CLIENT_REMOTE_SELECTION[1].module,
                CLIENT_REMOTE_SELECTION[0].module,
            ]
        );
    }
}
