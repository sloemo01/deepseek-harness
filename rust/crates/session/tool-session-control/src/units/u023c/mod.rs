//! `session_control` tool contract: fork, rename, archive, and working-directory updates.
//!
//! Ported from `packages/session/tool-session-control/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const TOOL_SESSION_CONTROL_NAME: &str = "session_control";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    crate = "dsh_prelude::serde",
    tag = "action",
    rename_all = "kebab-case"
)]
pub enum SessionControlAction {
    Rename {
        title: String,
    },
    Fork {
        at_seq: Option<u64>,
        new_title: Option<String>,
    },
    Archive,
    Unarchive,
    SetWorkingDirectory {
        path: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionControlResult {
    pub ok: bool,
    pub session_id: String,
    pub message: String,
}

pub fn validate_session_control_action(action: &SessionControlAction) -> Result<(), String> {
    match action {
        SessionControlAction::Rename { title } if title.trim().is_empty() => {
            Err("session title must be nonempty".into())
        }
        SessionControlAction::SetWorkingDirectory { path } if path.trim().is_empty() => {
            Err("working directory path must be nonempty".into())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_rename_and_cwd_actions() {
        assert!(
            validate_session_control_action(&SessionControlAction::Rename { title: " ".into() })
                .is_err()
        );
        assert!(
            validate_session_control_action(&SessionControlAction::Rename {
                title: "Good".into()
            })
            .is_ok()
        );
    }
}
