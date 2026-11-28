//! Default model selection for an Agent without a session-specific selection.
//!
//! Ported from `packages/core/agent-default-model/src/index.ts`.

use std::sync::{Arc, RwLock};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio::sync::Mutex;

/// Resolved model selection projected onto the Agent-facing contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ModelSelection {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

/// Errors from default-model validation or persistence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultModelError {
    EmptyProvider,
    EmptyModel,
    SaveFailed(String),
}

impl std::fmt::Display for DefaultModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyProvider => write!(f, "default model provider must be nonempty"),
            Self::EmptyModel => write!(f, "default model id must be nonempty"),
            Self::SaveFailed(msg) => write!(f, "config editor save failed: {msg}"),
        }
    }
}

impl std::error::Error for DefaultModelError {}

/// Narrow cross-lane facade for optional profile/config persistence (`boot/config-editor`).
#[async_trait]
pub trait ConfigEditorFacade: Send + Sync {
    async fn save_default_model(&self, next: &ModelSelection) -> Result<(), String>;
}

/// Volatile default-model configuration backing `AgentDefaultModelConfig`.
#[derive(Clone)]
pub struct AgentDefaultModelConfig {
    current: Arc<RwLock<ModelSelection>>,
    editor: Option<Arc<dyn ConfigEditorFacade>>,
    save_lock: Arc<Mutex<()>>,
}

impl AgentDefaultModelConfig {
    pub fn new(
        provider: impl Into<String>,
        model: impl Into<String>,
        reasoning_effort: Option<String>,
        editor: Option<Arc<dyn ConfigEditorFacade>>,
    ) -> Result<Self, DefaultModelError> {
        let provider = provider.into();
        let model = model.into();
        if provider.is_empty() {
            return Err(DefaultModelError::EmptyProvider);
        }
        if model.is_empty() {
            return Err(DefaultModelError::EmptyModel);
        }
        Ok(Self {
            current: Arc::new(RwLock::new(ModelSelection {
                provider,
                model,
                reasoning_effort,
            })),
            editor,
            save_lock: Arc::new(Mutex::new(())),
        })
    }

    /// Read a detached snapshot of the current default model selection.
    pub fn current_selection(&self) -> ModelSelection {
        self.current
            .read()
            .expect("default model lock poisoned")
            .clone()
    }

    /// Update in-memory volatile configuration (e.g. after config reload).
    pub fn apply_volatile(&self, next: ModelSelection) -> Result<(), DefaultModelError> {
        if next.provider.is_empty() {
            return Err(DefaultModelError::EmptyProvider);
        }
        if next.model.is_empty() {
            return Err(DefaultModelError::EmptyModel);
        }
        *self.current.write().expect("default model lock poisoned") = next;
        Ok(())
    }

    /// Save the complete default model selection in submission order.
    ///
    /// A deployment without a config editor keeps its composition entry.
    /// A failed save rejects its caller without blocking later saves.
    pub async fn save_selection(&self, next: ModelSelection) -> Result<(), DefaultModelError> {
        if next.provider.is_empty() {
            return Err(DefaultModelError::EmptyProvider);
        }
        if next.model.is_empty() {
            return Err(DefaultModelError::EmptyModel);
        }
        let _guard = self.save_lock.lock().await;
        if let Some(editor) = &self.editor {
            editor
                .save_default_model(&next)
                .await
                .map_err(DefaultModelError::SaveFailed)?;
        }
        *self.current.write().expect("default model lock poisoned") = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FlakyEditor(AtomicUsize);

    #[async_trait]
    impl ConfigEditorFacade for FlakyEditor {
        async fn save_default_model(&self, _next: &ModelSelection) -> Result<(), String> {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                Err("disk full".to_owned())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn failed_save_does_not_block_subsequent_saves() {
        let rt = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let editor = Arc::new(FlakyEditor(AtomicUsize::new(0)));
            let svc =
                AgentDefaultModelConfig::new("deepseek", "deepseek-chat", None, Some(editor))
                    .unwrap();

            let err = svc
                .save_selection(ModelSelection {
                    provider: "deepseek".into(),
                    model: "deepseek-reasoner".into(),
                    reasoning_effort: Some("high".into()),
                })
                .await;
            assert!(err.is_err());
            assert_eq!(svc.current_selection().model, "deepseek-chat");

            svc.save_selection(ModelSelection {
                provider: "deepseek".into(),
                model: "deepseek-reasoner".into(),
                reasoning_effort: Some("medium".into()),
            })
            .await
            .unwrap();
            assert_eq!(svc.current_selection().model, "deepseek-reasoner");
            assert_eq!(
                svc.current_selection().reasoning_effort.as_deref(),
                Some("medium")
            );
        });
    }
}
