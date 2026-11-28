//! Tmux environment detection and context rendering.
//!
//! Ported from `packages/context/tmux-context/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TmuxContext {
    pub socket_path: String,
    pub pane_id: Option<String>,
}

pub fn parse_tmux_env(tmux_var: Option<&str>, tmux_pane: Option<&str>) -> Option<TmuxContext> {
    let raw = tmux_var?.trim();
    if raw.is_empty() {
        return None;
    }
    let socket_path = raw.split(',').next().unwrap_or(raw).to_owned();
    Some(TmuxContext {
        socket_path,
        pane_id: tmux_pane
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    })
}

pub fn render_tmux_context(ctx: &TmuxContext) -> String {
    match &ctx.pane_id {
        Some(pane) => format!(
            "Running inside tmux (socket={}, pane={pane})",
            ctx.socket_path
        ),
        None => format!("Running inside tmux (socket={})", ctx.socket_path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tmux_socket_and_pane() {
        let ctx = parse_tmux_env(Some("/tmp/tmux-501/default,1234,0"), Some("%3")).unwrap();
        assert_eq!(ctx.socket_path, "/tmp/tmux-501/default");
        assert_eq!(ctx.pane_id.as_deref(), Some("%3"));
        assert!(render_tmux_context(&ctx).contains("pane=%3"));
    }
}
