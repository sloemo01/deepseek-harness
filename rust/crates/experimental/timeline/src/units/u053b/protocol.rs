//! Owner RPC protocol vocabulary for Timeline edits.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::records::{
    Annotation, AnnotationTarget, ControlAction, ControlDelivery, ControlTarget, Priority,
};

pub const TIMELINE_CHANNEL: &str = "/timeline";
pub const TIMELINE_EDIT: &str = "edit";
pub const TIMELINE_LOCALE: &str = "locale";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action")]
pub enum UserEdit {
    #[serde(rename = "import")]
    Import {
        #[serde(rename = "sessionId")]
        session_id: String,
        id: String,
        content: String,
        #[serde(default)]
        copy: bool,
        #[serde(rename = "continue", default)]
        continue_work: bool,
    },
    #[serde(rename = "remove")]
    Remove {
        #[serde(rename = "sessionId")]
        session_id: String,
        tree: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft: Option<bool>,
    },
    #[serde(rename = "control")]
    Control {
        #[serde(rename = "sessionId")]
        session_id: String,
        target: ControlTarget,
        id: String,
        intent: ControlAction,
        text: String,
    },
    #[serde(rename = "delivery")]
    Delivery {
        #[serde(rename = "sessionId")]
        session_id: String,
        id: String,
        delivery: ControlDelivery,
    },
    #[serde(rename = "annotate")]
    Annotate {
        #[serde(rename = "sessionId")]
        session_id: String,
        target: AnnotationTarget,
        id: String,
        text: String,
    },
    #[serde(rename = "priority")]
    Priority {
        #[serde(rename = "sessionId")]
        session_id: String,
        tree: String,
        task: String,
        priority: Option<Priority>,
    },
}

impl UserEdit {
    pub fn session_id(&self) -> &str {
        match self {
            Self::Import { session_id, .. }
            | Self::Remove { session_id, .. }
            | Self::Control { session_id, .. }
            | Self::Delivery { session_id, .. }
            | Self::Annotate { session_id, .. }
            | Self::Priority { session_id, .. } => session_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action")]
pub enum UserEditResult {
    #[serde(rename = "import")]
    Import {
        tree: String,
        reused: bool,
        notified: bool,
    },
    #[serde(rename = "remove")]
    Remove {
        removed: bool,
        notified: bool,
        #[serde(default)]
        draft: bool,
    },
    #[serde(rename = "control")]
    Control {
        annotation: Annotation,
        dispatch: bool,
        context: Value,
    },
    #[serde(rename = "delivery")]
    Delivery,
    #[serde(rename = "annotate")]
    Annotate {
        annotation: Annotation,
        context: Value,
    },
    #[serde(rename = "priority")]
    Priority,
}
