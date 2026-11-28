//! Harness developer context: captures workspace git/build environment metadata for prompts.
//!
//! Ported from `packages/context/harness-dev-context/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct HarnessDevContext {
    pub workspace_root: String,
    pub os: String,
    pub arch: String,
    pub git_branch: Option<String>,
    pub rust_workspace: bool,
}

pub fn render_harness_dev_context(ctx: &HarnessDevContext) -> String {
    let mut lines = vec![
        format!("Workspace: {}", ctx.workspace_root),
        format!("Platform: {}/{}", ctx.os, ctx.arch),
    ];
    if let Some(branch) = &ctx.git_branch {
        lines.push(format!("Git branch: {branch}"));
    }
    if ctx.rust_workspace {
        lines.push("Runtime: native Rust workspace".into());
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_dev_context_lines() {
        let rendered = render_harness_dev_context(&HarnessDevContext {
            workspace_root: "/repo".into(),
            os: "macos".into(),
            arch: "aarch64".into(),
            git_branch: Some("main".into()),
            rust_workspace: true,
        });
        assert!(rendered.contains("Git branch: main"));
        assert!(rendered.contains("native Rust workspace"));
    }
}
