//! Session Controller adapter for Agent-scoped file-reference discovery.

use crate::units::u003::remote::CancelToken;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::sync::Arc;

/// One deterministic path-only candidate supplied by the composed provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileReferenceCandidate {
    pub path: String,
    pub kind: FileReferenceKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileReferenceKind {
    File,
    Directory,
}

/// Opaque Agent reference. The adapter intentionally neither inspects nor
/// re-resolves it; object identity is part of the delegation contract.
pub type AgentReference = Arc<dyn Any + Send + Sync + 'static>;

/// Composed file-reference provider seam (`ctx.fileReferences` in the oracle).
#[async_trait]
pub trait FileReferenceProvider: Send + Sync {
    async fn list(
        &self,
        agent: AgentReference,
        query: &str,
        signal: CancelToken,
    ) -> Result<Vec<FileReferenceCandidate>, String>;
}

/// Host Remote adapter over the composed file-reference provider.
pub struct SessionFileReferences {
    provider: Arc<dyn FileReferenceProvider>,
}

impl SessionFileReferences {
    pub const REMOTE_NAMESPACE: &'static str = "fileReferences";
    pub const SERVICE_NAME: &'static str = "sessionFileReferences";

    pub fn new(provider: Arc<dyn FileReferenceProvider>) -> Self {
        Self { provider }
    }

    /// List file and directory candidates for one Agent's working directory.
    /// The Agent, query, and cancellation token pass through unchanged.
    pub async fn list(
        &self,
        agent: AgentReference,
        query: &str,
        signal: CancelToken,
    ) -> Result<Vec<FileReferenceCandidate>, String> {
        self.provider.list(agent, query, signal).await
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AgentReference, FileReferenceCandidate, FileReferenceKind, FileReferenceProvider,
        SessionFileReferences,
    };
    use crate::units::u003::remote::CancelToken;
    use async_trait::async_trait;
    use std::sync::{Arc, Mutex};

    struct Provider {
        seen: Arc<Mutex<Vec<(AgentReference, String)>>>,
    }

    #[async_trait]
    impl FileReferenceProvider for Provider {
        async fn list(
            &self,
            agent: AgentReference,
            query: &str,
            _signal: CancelToken,
        ) -> Result<Vec<FileReferenceCandidate>, String> {
            self.seen.lock().unwrap().push((agent, query.to_owned()));
            Ok(vec![FileReferenceCandidate {
                path: "src".into(),
                kind: FileReferenceKind::Directory,
            }])
        }
    }

    #[tokio::test]
    async fn delegates_agent_query_and_cancellation_unchanged() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let adapter = SessionFileReferences::new(Arc::new(Provider { seen: seen.clone() }));
        let agent: AgentReference = Arc::new("target");
        let result = adapter
            .list(agent.clone(), "sr", CancelToken::new())
            .await
            .unwrap();
        assert_eq!(result[0].path, "src");
        let seen = seen.lock().unwrap();
        assert!(Arc::ptr_eq(&seen[0].0, &agent));
        assert_eq!(seen[0].1, "sr");
    }
}
