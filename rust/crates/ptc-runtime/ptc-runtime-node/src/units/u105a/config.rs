//! Loader-visible Node PTC execution configuration and exact validation rules.

use serde::{Deserialize, Serialize};

pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;
pub const DEFAULT_TIMEOUT_MS: u64 = 120_000;
pub const DEFAULT_MAX_TIMEOUT_MS: u64 = 600_000;
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 67_108_864;
pub const DEFAULT_MAX_OLD_GENERATION_SIZE_MB: usize = 512;
pub const DEFAULT_MAX_MESSAGE_BYTES: usize = 134_217_728;
pub const DEFAULT_MAX_PENDING_CALLS: usize = 128;
pub const DEFAULT_STOP_GRACE_MS: u64 = 3_000;
pub const DEFAULT_GRACE_MS: u64 = 3_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExecutionModeKind {
    PerCall,
    PersistentInMemory,
    VmScript,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum LaunchConfig {
    NodeScript {
        executable: String,
        #[serde(default)]
        bootstrap_path: Option<String>,
    },
    Embedded {
        executable: String,
    },
}

/// Deployment-varying runtime bounds and launch choices after loader defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedConfig {
    pub launch: LaunchConfig,
    pub execution_mode: ExecutionModeKind,
    pub script_persistence: bool,
    pub repl_scoped: bool,
    pub timeout_ms: u64,
    pub max_timeout_ms: u64,
    pub max_output_bytes: usize,
    pub max_old_generation_size_mb: usize,
    pub max_message_bytes: usize,
    pub max_pending_calls: usize,
    pub stop_grace_ms: u64,
    pub grace_ms: u64,
}

impl Default for ResolvedConfig {
    fn default() -> Self {
        Self {
            launch: LaunchConfig::NodeScript {
                executable: "node".into(),
                bootstrap_path: None,
            },
            execution_mode: ExecutionModeKind::PersistentInMemory,
            script_persistence: false,
            repl_scoped: true,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            max_timeout_ms: DEFAULT_MAX_TIMEOUT_MS,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
            max_old_generation_size_mb: DEFAULT_MAX_OLD_GENERATION_SIZE_MB,
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
            max_pending_calls: DEFAULT_MAX_PENDING_CALLS,
            stop_grace_ms: DEFAULT_STOP_GRACE_MS,
            grace_ms: DEFAULT_GRACE_MS,
        }
    }
}

/// Select scoped REPL when omitted: true for persistent-in-memory in current
/// harness configuration and false in other modes.
pub fn resolve_repl_scoped(execution_mode: ExecutionModeKind, explicit: Option<bool>) -> bool {
    explicit.unwrap_or(execution_mode == ExecutionModeKind::PersistentInMemory)
}

/// Validate resolved Node limits and launch mode combinations.
pub fn validate_config(config: &ResolvedConfig) -> Result<(), String> {
    if config.script_persistence && config.execution_mode != ExecutionModeKind::VmScript {
        return Err("ptc-runtime-node: scriptPersistence requires executionMode: vm-script".into());
    }
    if config.repl_scoped && config.execution_mode != ExecutionModeKind::PersistentInMemory {
        return Err(
            "ptc-runtime-node: replScoped requires executionMode: persistent-in-memory".into(),
        );
    }
    for (key, value) in [
        ("timeoutMs", config.timeout_ms),
        ("maxTimeoutMs", config.max_timeout_ms),
        ("stopGraceMs", config.stop_grace_ms),
        ("graceMs", config.grace_ms),
    ] {
        if value == 0 {
            return Err(format!(
                "ptc-runtime-node: {key} must be positive and finite"
            ));
        }
        if value > MAX_TIMER_DELAY_MS {
            return Err(format!(
                "ptc-runtime-node: {key} exceeds the supported timer range"
            ));
        }
    }
    for (key, value) in [
        ("maxOutputBytes", config.max_output_bytes),
        ("maxOldGenerationSizeMb", config.max_old_generation_size_mb),
        ("maxMessageBytes", config.max_message_bytes),
        ("maxPendingCalls", config.max_pending_calls),
    ] {
        if value == 0 {
            return Err(format!(
                "ptc-runtime-node: {key} must be positive and finite"
            ));
        }
    }
    if config.max_output_bytes < 4 {
        return Err("ptc-runtime-node: maxOutputBytes must be an integer of at least 4".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_mode_combinations_with_exact_messages() {
        let config = ResolvedConfig {
            script_persistence: true,
            ..ResolvedConfig::default()
        };
        assert_eq!(
            validate_config(&config).unwrap_err(),
            "ptc-runtime-node: scriptPersistence requires executionMode: vm-script"
        );
    }

    #[test]
    fn rejects_timer_and_output_ranges() {
        let config = ResolvedConfig {
            timeout_ms: MAX_TIMER_DELAY_MS + 1,
            ..ResolvedConfig::default()
        };
        assert_eq!(
            validate_config(&config).unwrap_err(),
            "ptc-runtime-node: timeoutMs exceeds the supported timer range"
        );
        let config = ResolvedConfig {
            max_output_bytes: 3,
            ..ResolvedConfig::default()
        };
        assert_eq!(
            validate_config(&config).unwrap_err(),
            "ptc-runtime-node: maxOutputBytes must be an integer of at least 4"
        );
    }
}
