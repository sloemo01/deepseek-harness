//! `present` tool contract for declaring turn deliverables (files, artifacts, links).
//!
//! Ported from `packages/deliverables/tool-present/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const TOOL_PRESENT_NAME: &str = "present";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum DeliverableKind {
    File,
    Link,
    Artifact,
    Summary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DeliverableItem {
    pub kind: DeliverableKind,
    pub title: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

pub fn validate_deliverable(item: &DeliverableItem) -> Result<(), String> {
    if item.title.trim().is_empty() {
        return Err("deliverable title must be nonempty".into());
    }
    if item.target.trim().is_empty() {
        return Err("deliverable target must be nonempty".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_deliverable_fields() {
        let d = DeliverableItem {
            kind: DeliverableKind::File,
            title: "Report".into(),
            target: "out/report.md".into(),
            description: None,
        };
        assert!(validate_deliverable(&d).is_ok());
    }
}
