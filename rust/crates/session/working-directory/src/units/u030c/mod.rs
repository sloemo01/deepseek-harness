//! Session working directory projection (`working-directory/changed`).
//!
//! Ported from `packages/session/working-directory/src/index.ts`.

use std::path::PathBuf;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

pub const WORKING_DIRECTORY_CHANGED_EVENT: &str = "working-directory/changed";

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkingDirectoryState {
    pub current_dir: Option<PathBuf>,
    pub updated_at_seq: Option<u64>,
}

impl WorkingDirectoryState {
    pub fn apply_event(&mut self, kind: &str, seq: u64, data: &Value) {
        if kind == WORKING_DIRECTORY_CHANGED_EVENT
            && let Some(dir) = data
                .get("path")
                .or_else(|| data.get("cwd"))
                .and_then(Value::as_str)
            && !dir.is_empty()
        {
            self.current_dir = Some(PathBuf::from(dir));
            self.updated_at_seq = Some(seq);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn tracks_working_directory_changes() {
        let mut wd = WorkingDirectoryState::default();
        wd.apply_event(
            WORKING_DIRECTORY_CHANGED_EVENT,
            2,
            &json!({ "cwd": "/repo" }),
        );
        assert_eq!(wd.current_dir, Some(PathBuf::from("/repo")));
        assert_eq!(wd.updated_at_seq, Some(2));
    }
}
