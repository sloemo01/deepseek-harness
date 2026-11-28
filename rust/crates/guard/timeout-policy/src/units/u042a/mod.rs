//! Tool & step timeout policy: resolves per-tool and global timeout bounds with strict clamping.
//!
//! Ported from `packages/guard/timeout-policy/src/index.ts`.

use std::collections::HashMap;
use std::time::Duration;

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TimeoutPolicyConfig {
    pub default_tool_timeout_ms: u64,
    pub max_tool_timeout_ms: u64,
    #[serde(default)]
    pub per_tool_overrides_ms: HashMap<String, u64>,
}

impl Default for TimeoutPolicyConfig {
    fn default() -> Self {
        Self {
            default_tool_timeout_ms: 120_000,
            max_tool_timeout_ms: 600_000,
            per_tool_overrides_ms: HashMap::new(),
        }
    }
}

/// Resolve the effective timeout for a tool call, clamped to `[1ms, max_tool_timeout_ms]`.
pub fn resolve_tool_timeout(
    cfg: &TimeoutPolicyConfig,
    tool_name: &str,
    requested_ms: Option<u64>,
) -> Duration {
    let base = requested_ms
        .or_else(|| cfg.per_tool_overrides_ms.get(tool_name).copied())
        .unwrap_or(cfg.default_tool_timeout_ms);
    let max_ms = cfg.max_tool_timeout_ms.max(1);
    Duration::from_millis(base.clamp(1, max_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_overrides_and_clamps_to_max() {
        let mut cfg = TimeoutPolicyConfig::default();
        cfg.per_tool_overrides_ms.insert("bash".into(), 30_000);
        assert_eq!(
            resolve_tool_timeout(&cfg, "bash", None),
            Duration::from_millis(30_000)
        );
        assert_eq!(
            resolve_tool_timeout(&cfg, "bash", Some(999_999)),
            Duration::from_millis(600_000)
        );
        assert_eq!(
            resolve_tool_timeout(&cfg, "other", None),
            Duration::from_millis(120_000)
        );
    }
}
