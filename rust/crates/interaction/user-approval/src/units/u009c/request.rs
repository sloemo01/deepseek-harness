//! Readonly same-process approval question value.

use std::sync::Arc;

use dsh_core::ids::ToolCallId;
use tokio_util::sync::CancellationToken;

use super::facades::ApprovalAgent;
use super::types::DisplayReason;

/// Readonly same-process permission question. `call_id` links to an already
/// presented tool call, so arguments are not duplicated here.
///
/// The value is cheap to clone for the native listener chain; clones share the
/// exact agent handle and cancellation token, matching the borrowed readonly
/// request object of the TypeScript oracle.
#[derive(Clone)]
pub struct ApprovalRequest {
    agent: Arc<dyn ApprovalAgent>,
    tool_name: String,
    call_id: Option<ToolCallId>,
    reason: Option<String>,
    display_reason: Option<DisplayReason>,
    signal: Option<CancellationToken>,
}

impl ApprovalRequest {
    pub fn new(agent: Arc<dyn ApprovalAgent>, tool_name: impl Into<String>) -> Self {
        Self {
            agent,
            tool_name: tool_name.into(),
            call_id: None,
            reason: None,
            display_reason: None,
            signal: None,
        }
    }

    pub fn with_call_id(mut self, call_id: ToolCallId) -> Self {
        self.call_id = Some(call_id);
        self
    }

    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    pub fn with_display_reason(mut self, reason: DisplayReason) -> Self {
        self.display_reason = Some(reason);
        self
    }

    pub fn with_signal(mut self, signal: CancellationToken) -> Self {
        self.signal = Some(signal);
        self
    }

    /// The agent on whose behalf the question is asked.
    pub fn agent(&self) -> &Arc<dyn ApprovalAgent> {
        &self.agent
    }

    /// The tool the question is about (presentation and audit).
    pub fn tool_name(&self) -> &str {
        &self.tool_name
    }

    /// The exact tool call being decided, when the asker has one.
    pub fn call_id(&self) -> Option<&ToolCallId> {
        self.call_id.as_ref()
    }

    /// The asker's human-readable explanation of why it is asking.
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    /// Localized presentation only; never persisted in approval audit events.
    pub fn display_reason(&self) -> Option<&DisplayReason> {
        self.display_reason.as_ref()
    }

    /// Cancellation lifetime of the pending request.
    pub fn signal(&self) -> Option<&CancellationToken> {
        self.signal.as_ref()
    }
}

/// Client-safe payload shape declared for the approval answerer waterfall.
///
/// In the TypeScript type system this is a separate interface that
/// `ApprovalRequest` extends while repeating the same readonly fields; at
/// runtime the service passes one borrowed object. The Rust value above is
/// already the same immutable runtime shape, so the event contract is an alias.
pub type ApprovalRequestEvent = ApprovalRequest;
