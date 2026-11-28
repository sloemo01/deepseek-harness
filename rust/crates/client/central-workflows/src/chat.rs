//! Keyed Chat-node routing glue.
//!
//! In the oracle composition, `conversation.chat.node` is a keyed slot: the
//! Chat flow routes each view node by `kind` and the workflow-run plugin's
//! registration claims the `workflow-run` key. The native slot registry
//! (`dsh-client-ui-renderer`) models keyed routing as chain selection, and
//! GPUI entities must be created inside a render context, which slot
//! component closures do not receive. The wiring therefore splits into two
//! halves:
//!
//! - [`KeyedChatNode`] materializes the typed routing decision the Chat flow
//!   makes, and
//! - [`render_workflow_chat_node`] constructs the native panel entity at the
//!   render site, where `Window`/`Context` are available.

use std::rc::Rc;

use dsh_client_ui_workflow_run::units::u156c::{
    OpenSession, SessionId, WORKFLOW_RUN_KIND, WorkflowRunChatData, WorkflowRunPanel,
};
use dsh_ui_prelude::gpui::{AnyElement, Context, Window};

use crate::definition::CentralViewNode;

/// Oracle slot name for keyed Chat node routing.
pub const CONVERSATION_CHAT_NODE_SLOT: &str = "conversation.chat.node";

/// Oracle registration key claiming workflow-run nodes inside the keyed seat.
pub const WORKFLOW_RUN_CHAT_KEY: &str = "workflow-run";

/// Typed routing decision for one materialized Chat node. The Chat flow
/// matches on this instead of re-inspecting type-erased payloads.
pub enum KeyedChatNode {
    /// Durable workflow-run node with its exact keyed payload.
    WorkflowRun(Rc<WorkflowRunChatData>),
    /// A node kind owned by another lane; the central wiring deliberately
    /// does not interpret it.
    Foreign,
}

/// Route one materialized view node to its keyed owner. Returns `None` for
/// nodes whose target is not `chat`.
pub fn route_chat_node(node: &CentralViewNode) -> Option<KeyedChatNode> {
    if node.target != "chat" {
        return None;
    }
    if node.kind == WORKFLOW_RUN_KIND {
        if let Some(data) = node.data.clone().downcast::<WorkflowRunChatData>().ok() {
            return Some(KeyedChatNode::WorkflowRun(data));
        }
    }
    Some(KeyedChatNode::Foreign)
}

/// Construct the native workflow-run panel entity for one routed node. This
/// is the exact instantiation the oracle keyed registration performs through
/// its Component; GPUI requires it at a render site with entity-creation
/// context.
///
/// `node_key` keys the entity so durable remounts intentionally reinitialize
/// manual disclosure choices, matching the React renderer semantics
/// documented on the panel unit.
pub fn render_workflow_chat_node(
    node_key: &str,
    data: WorkflowRunChatData,
    parent_session_id: SessionId,
    open_session: OpenSession,
    window: &mut Window,
    cx: &mut Context<WorkflowRunPanel>,
) -> WorkflowRunPanel {
    WorkflowRunPanel::new(node_key, data, parent_session_id, open_session, window, cx)
}

/// Panel-instantiation plan for call sites that render through `cx.new`.
/// Keeps the panel constructor arguments together so the Chat flow lane binds
/// exactly one entity per node key.
pub struct WorkflowChatNodePlan {
    /// Stable node key (the Conversation context key).
    pub node_key: String,
    /// Exact keyed payload.
    pub data: WorkflowRunChatData,
}

impl WorkflowChatNodePlan {
    /// Plan one routed node, or `None` when the node is not a workflow run.
    pub fn from_node(node: &CentralViewNode) -> Option<Self> {
        match route_chat_node(node) {
            Some(KeyedChatNode::WorkflowRun(data)) => Some(Self {
                node_key: node.key.clone(),
                data: (*data).clone(),
            }),
            _ => None,
        }
    }
}

/// Type-erasure helper: extract the workflow payload from any element-bearing
/// owner-prop bag without interpreting foreign kinds. Used by slot adapters.
pub fn workflow_payload(node: &CentralViewNode) -> Option<Rc<WorkflowRunChatData>> {
    node.data.clone().downcast::<WorkflowRunChatData>().ok()
}

/// Render products are ordinary `AnyElement`s at the panel boundary; this
/// alias documents the handoff type for the Chat flow lane.
pub type RenderedChatNode = AnyElement;
