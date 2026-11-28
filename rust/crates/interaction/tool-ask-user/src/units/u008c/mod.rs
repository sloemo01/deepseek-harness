//! Migration unit `u008c`: the `ask_user_question` tool for
//! `packages/interaction/tool-ask-user` (`index.ts` and `timed.ts`).
//!
//! The tool is the model-facing Consumer of the user-questions capability
//! seam: it pauses until a UI provider returns a human answer, then feeds
//! that answer back into the agent loop as an ordinary tool result. Two modes
//! exist, selected by configuration:
//!
//! - `legacy` (default): a blocking wait with no timeout parameter.
//! - `timed`: an opt-in foreground wait whose expiry returns a pending result
//!   instead of an answer batch; the questions remain answerable and a late
//!   reply arrives as a user message.
//!
//! Cross-lane seams (`ctx.tools`, `ctx.userQuestions`, `Agent`, `ToolCallId`)
//! are narrow local facades in [`facade`], documented there; integration
//! replaces them with the owning lanes' types without changing behavior here.

pub mod canonical;
pub mod facade;
pub mod legacy;
pub mod questions;
pub mod schema;
pub mod timed;

use std::sync::Arc;

use dsh_prelude::serde::Deserialize;
use facade::{ToolError, ToolRegistry, UserQuestions};
use schema::MAX_TIMEOUT_SECONDS;

/// Which tool definition this plugin row selects (`mode` in the oracle's
/// `Config`). Defaults to the blocking legacy tool.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Blocking legacy tool with no timeout parameter.
    #[default]
    Legacy,
    /// Opt-in timed tool with the foreground wait parameter.
    Timed,
}

/// Cordis row selecting the tool schema and its default foreground wait
/// (`Config` in the oracle's `index.ts`).
///
/// The oracle validates through schemastery: `mode` defaults to `legacy` and
/// `timeout` to 120, with `timeout` restricted to `-1` or a positive integer
/// up to 2147483 seconds. [`Config::validate`] reproduces that validation;
/// misconfiguration fails loud at load, matching the oracle's zod boundary.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Config {
    /// Tool definition selected by this row.
    #[serde(default)]
    pub mode: Mode,
    /// Foreground wait before automatic continuation, in seconds.
    #[serde(default = "default_timeout")]
    pub timeout: i64,
}

fn default_timeout() -> i64 {
    120
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::Legacy,
            timeout: default_timeout(),
        }
    }
}

impl Config {
    /// Reproduce the oracle's schemastery validation: `timeout` must be `-1`
    /// or an integer in `1..=2147483`. Rust's `i64` deserialization already
    /// enforces integrality for JSON integer input; integral JSON floats are
    /// accepted exactly as the oracle's `Number.isInteger` accepts them, so
    /// this range check is the remaining rule.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.timeout != -1 && !(1..=MAX_TIMEOUT_SECONDS).contains(&self.timeout) {
            return Err(ConfigError(format!(
                "timeout must be -1 or a positive integer up to 2147483 seconds, got {}",
                self.timeout
            )));
        }
        Ok(())
    }
}

/// Configuration rejected at the load boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid tool-ask-user config: {}", self.0)
    }
}

impl std::error::Error for ConfigError {}

/// Plugin name as the Loader records it (`name` in the oracle).
pub const NAME: &str = "tool-ask-user";

/// Register the configured `ask_user_question` tool definition
/// (`apply(ctx, config)` in the oracle).
///
/// The oracle reads `ctx.tools` and `ctx.userQuestions` from its injected
/// cordis context; the facades here take both seams as explicit parameters
/// because the Rust cordis runtime is owned by another lane.
///
/// # Errors
///
/// Returns an error when the configuration fails the oracle's validation or,
/// in timed mode, when the configured default timeout is invalid — both fail
/// loud at registration, never inside a later tool call.
pub fn apply(
    registry: &mut dyn ToolRegistry,
    user_questions: Arc<dyn UserQuestions>,
    config: &Config,
) -> Result<(), ApplyError> {
    config.validate().map_err(ApplyError::Config)?;
    match config.mode {
        Mode::Legacy => {
            registry.register(legacy::legacy_tool_definition(user_questions));
        }
        Mode::Timed => {
            let definition = timed::timed_tool_definition(user_questions, config.timeout)
                .map_err(ApplyError::Timeout)?;
            registry.register(definition);
        }
    }
    Ok(())
}

/// Failure of [`apply`].
#[derive(Debug)]
pub enum ApplyError {
    /// The row configuration failed validation.
    Config(ConfigError),
    /// The timed tool rejected the configured default timeout.
    Timeout(ToolError),
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApplyError::Config(error) => write!(f, "{error}"),
            ApplyError::Timeout(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ApplyError {}

/// Re-export of the oracle's validation entry point for the timed tool's
/// constructor-time timeout check (`validateTimeout` in `timed.ts`).
pub use canonical::{apply_canonical, canonical_definition};
pub use questions::validate_timeout as validate_timed_timeout;

#[cfg(test)]
mod tests;
