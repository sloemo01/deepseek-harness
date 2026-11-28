//! Session checkpoint policy: cadence triggers and retention pruning.
//!
//! Ported from `packages/session/session-checkpoint-policy/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct CheckpointPolicyConfig {
    pub every_n_turns: u64,
    pub max_retained: usize,
    pub checkpoint_before_compaction: bool,
}

impl Default for CheckpointPolicyConfig {
    fn default() -> Self {
        Self {
            every_n_turns: 5,
            max_retained: 20,
            checkpoint_before_compaction: true,
        }
    }
}

pub fn should_create_checkpoint(
    cfg: &CheckpointPolicyConfig,
    turn: u64,
    last_checkpoint_turn: Option<u64>,
    before_compaction: bool,
) -> bool {
    if before_compaction && cfg.checkpoint_before_compaction {
        return true;
    }
    if cfg.every_n_turns == 0 {
        return false;
    }
    let last = last_checkpoint_turn.unwrap_or(0);
    turn > last && (turn - last) >= cfg.every_n_turns
}

pub fn checkpoint_ids_to_prune(
    ordered_oldest_first: &[String],
    max_retained: usize,
) -> Vec<String> {
    if ordered_oldest_first.len() <= max_retained {
        return Vec::new();
    }
    ordered_oldest_first[..ordered_oldest_first.len() - max_retained].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_turn_cadence_and_prunes_oldest() {
        let cfg = CheckpointPolicyConfig::default();
        assert!(!should_create_checkpoint(&cfg, 3, Some(0), false));
        assert!(should_create_checkpoint(&cfg, 5, Some(0), false));
        assert!(should_create_checkpoint(&cfg, 1, Some(1), true));
        let prune = checkpoint_ids_to_prune(&["c1".into(), "c2".into(), "c3".into()], 2);
        assert_eq!(prune, vec!["c1"]);
    }
}
