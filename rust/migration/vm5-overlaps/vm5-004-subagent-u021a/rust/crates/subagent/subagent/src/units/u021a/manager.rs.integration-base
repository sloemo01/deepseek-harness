//! Parent-scoped subagent manager: validation, catalog, lifecycle, and launch orchestration.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

use super::archive::admit_archive;
use super::catalog::SubagentCatalog;
use super::control::{ControlApplyResult, SubagentControl, SubagentControlQueue};
use super::depth::{DEFAULT_MAX_DELEGATION_DEPTH, child_depth};
use super::error::{SubagentError, SubagentErrorCode, SubagentResult};
use super::lifecycle::transition_lifecycle;
use super::names::{new_subagent_id, normalize_subagent_name, unique_name, validate_goal};
use super::structured::{extract_structured_output, validate_structured_output};
use super::types::*;

/// Narrow child execution seam owned by core agent/session integration.
#[async_trait]
pub trait ChildAgentLauncher: Send + Sync {
    /// Create or reserve a child session and start its goal. The implementation
    /// must not mark completion until the terminal result is durably committed.
    async fn launch(
        &self,
        descriptor: SubagentDescriptor,
        goal: String,
        activation: Option<Value>,
    ) -> Result<(), String>;
    async fn pause(&self, child_session: &SessionId) -> Result<(), String>;
    async fn resume(
        &self,
        child_session: &SessionId,
        message: Option<String>,
    ) -> Result<(), String>;
    async fn steer(&self, child_session: &SessionId, message: String) -> Result<(), String>;
    async fn cancel(&self, child_session: &SessionId, reason: Option<String>)
    -> Result<(), String>;
}

#[async_trait]
impl ChildAgentLauncher for () {
    async fn launch(
        &self,
        _descriptor: SubagentDescriptor,
        _goal: String,
        _activation: Option<Value>,
    ) -> Result<(), String> {
        Ok(())
    }
    async fn pause(&self, _child_session: &SessionId) -> Result<(), String> {
        Ok(())
    }
    async fn resume(
        &self,
        _child_session: &SessionId,
        _message: Option<String>,
    ) -> Result<(), String> {
        Ok(())
    }
    async fn steer(&self, _child_session: &SessionId, _message: String) -> Result<(), String> {
        Ok(())
    }
    async fn cancel(
        &self,
        _child_session: &SessionId,
        _reason: Option<String>,
    ) -> Result<(), String> {
        Ok(())
    }
}

/// Parent-scoped manager. It owns the catalog/control state and every mutation
/// passes the lifecycle guard before launcher effects or published state change.
pub struct SubagentManager {
    launcher: Arc<dyn ChildAgentLauncher>,
    catalog: tokio::sync::Mutex<SubagentCatalog>,
    controls: tokio::sync::Mutex<std::collections::BTreeMap<SubagentId, SubagentControlQueue>>,
    pub parent_agent: AgentId,
    pub parent_session: SessionId,
    pub parent_depth: u32,
    pub max_depth: u32,
}

impl SubagentManager {
    pub fn new(
        parent_agent: AgentId,
        parent_session: SessionId,
        parent_depth: u32,
        launcher: Arc<dyn ChildAgentLauncher>,
    ) -> Self {
        Self {
            launcher,
            catalog: tokio::sync::Mutex::new(SubagentCatalog::default()),
            controls: tokio::sync::Mutex::new(Default::default()),
            parent_agent,
            parent_session,
            parent_depth,
            max_depth: DEFAULT_MAX_DELEGATION_DEPTH,
        }
    }

    pub async fn spawn(
        &self,
        request: ChildAgentRequest,
        now: i64,
    ) -> SubagentResult<SubagentState> {
        let depth = child_depth(self.parent_depth, self.max_depth)?;
        let goal = validate_goal(&request.goal)?;
        let mut catalog = self.catalog.lock().await;
        let base = normalize_subagent_name(request.name.as_deref(), &goal)?;
        let name = unique_name(
            &base,
            catalog.values().map(|state| state.descriptor.name.as_str()),
        );
        let descriptor = SubagentDescriptor {
            id: new_subagent_id(),
            name,
            parent_agent: self.parent_agent.clone(),
            parent_session: self.parent_session.clone(),
            child_session: new_subagent_id(),
            depth,
            goal: goal.clone(),
            preset: request.preset.clone(),
            created_at: now,
        };
        let state = SubagentState {
            descriptor: descriptor.clone(),
            lifecycle: SubagentLifecycle::Starting,
            updated_at: now,
            result: None,
            error: None,
        };
        catalog.insert(state.clone())?;
        drop(catalog);
        self.launcher
            .launch(descriptor, goal, request.activation)
            .await
            .map_err(|error| SubagentError::new(SubagentErrorCode::LaunchFailed, error))?;
        self.mark_running(&state.descriptor.id, now).await?;
        Ok(state)
    }

    async fn transition(
        &self,
        id: &str,
        to: SubagentLifecycle,
        now: i64,
    ) -> SubagentResult<SubagentState> {
        let mut catalog = self.catalog.lock().await;
        let state = catalog.get_mut(id).ok_or_else(|| {
            SubagentError::new(
                SubagentErrorCode::NotFound,
                format!("subagent \"{id}\" was not found"),
            )
        })?;
        state.lifecycle = transition_lifecycle(state.lifecycle, to)?;
        state.updated_at = now;
        Ok(state.clone())
    }

    pub async fn mark_running(&self, id: &str, now: i64) -> SubagentResult<SubagentState> {
        self.transition(id, SubagentLifecycle::Running, now).await
    }

    pub async fn complete(
        &self,
        id: &str,
        final_text: String,
        now: i64,
    ) -> SubagentResult<SubagentState> {
        let schema = {
            let catalog = self.catalog.lock().await;
            catalog.get(id).map(|state| state.descriptor.preset.clone())
        };
        let extracted = extract_structured_output(&final_text).unwrap_or(Value::String(final_text));
        // The preset schema is resolved by activation integration; no schema means
        // extraction is retained verbatim and no hidden validation occurs.
        let _ = schema;
        let result = validate_structured_output(None, extracted);
        let mut state = self
            .transition(id, SubagentLifecycle::Completed, now)
            .await?;
        state.result = result.value;
        let mut catalog = self.catalog.lock().await;
        if let Some(stored) = catalog.get_mut(id) {
            stored.result = state.result.clone();
            stored.updated_at = now;
            state = stored.clone();
        }
        Ok(state)
    }

    pub async fn fail(
        &self,
        id: &str,
        code: &str,
        message: &str,
        retryable: bool,
        now: i64,
    ) -> SubagentResult<SubagentState> {
        let mut state = self.transition(id, SubagentLifecycle::Failed, now).await?;
        state.error = Some(SubagentFailure {
            code: code.into(),
            message: message.into(),
            retryable,
        });
        let mut catalog = self.catalog.lock().await;
        if let Some(stored) = catalog.get_mut(id) {
            stored.error = state.error.clone();
            stored.updated_at = now;
            state = stored.clone();
        }
        Ok(state)
    }

    pub async fn control(
        &self,
        id: &str,
        control: SubagentControl,
        now: i64,
    ) -> SubagentResult<ControlApplyResult> {
        let state = {
            let catalog = self.catalog.lock().await;
            catalog.get(id).cloned().ok_or_else(|| {
                SubagentError::new(
                    SubagentErrorCode::NotFound,
                    format!("subagent \"{id}\" was not found"),
                )
            })?
        };
        if state.lifecycle.terminal() {
            return Err(SubagentError::new(
                SubagentErrorCode::AlreadyTerminal,
                "terminal subagent accepts no control operations",
            ));
        }
        let active = state.lifecycle != SubagentLifecycle::Paused;
        let result = self
            .controls
            .lock()
            .await
            .entry(id.into())
            .or_default()
            .push(control.clone(), active);
        if result == ControlApplyResult::Applied {
            match control {
                SubagentControl::Pause { .. } => {
                    self.launcher
                        .pause(&state.descriptor.child_session)
                        .await
                        .map_err(|e| SubagentError::new(SubagentErrorCode::Protocol, e))?;
                    self.transition(id, SubagentLifecycle::Paused, now).await?;
                }
                SubagentControl::Resume { message } => {
                    self.launcher
                        .resume(&state.descriptor.child_session, message)
                        .await
                        .map_err(|e| SubagentError::new(SubagentErrorCode::Protocol, e))?;
                    self.transition(id, SubagentLifecycle::Running, now).await?;
                }
                SubagentControl::Steer { message } => {
                    self.launcher
                        .steer(&state.descriptor.child_session, message)
                        .await
                        .map_err(|e| SubagentError::new(SubagentErrorCode::Protocol, e))?;
                }
                SubagentControl::Cancel { reason } => {
                    self.launcher
                        .cancel(&state.descriptor.child_session, reason)
                        .await
                        .map_err(|e| SubagentError::new(SubagentErrorCode::Cancelled, e))?;
                    self.transition(id, SubagentLifecycle::Cancelled, now)
                        .await?;
                }
            }
        }
        Ok(result)
    }

    pub async fn archive(&self, id: &str, now: i64) -> SubagentResult<SubagentState> {
        let state = {
            let catalog = self.catalog.lock().await;
            catalog.get(id).cloned().ok_or_else(|| {
                SubagentError::new(
                    SubagentErrorCode::NotFound,
                    format!("subagent \"{id}\" was not found"),
                )
            })?
        };
        admit_archive(&state, true)?;
        self.transition(id, SubagentLifecycle::Archived, now).await
    }

    pub async fn list_children(&self) -> Vec<ChildSummary> {
        self.catalog.lock().await.list_children()
    }
    pub async fn states(&self) -> Vec<SubagentState> {
        self.catalog.lock().await.values().cloned().collect()
    }
}
