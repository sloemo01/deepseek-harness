//! Configuration vocabulary for the replay-aware basic compaction backend.
//!
//! The field names intentionally mirror the TypeScript plugin configuration in
//! `packages/compaction/compaction-basic`.  They serialize in camelCase so a
//! migrated `cordis.yml` overlay keeps the same externally visible shape.

use serde::{Deserialize, Serialize};

/// Policy fields shared by the default policy and exact model overrides.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CompactionPolicyConfig {
    /// Window fraction for pressure; capped at context window minus reserved
    /// output and `headroom_tokens`. Defaults to `0.8`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threshold_ratio: Option<f64>,
    /// Additional pressure headroom beyond the routed output reservation.
    /// Defaults to `65536`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headroom_tokens: Option<u64>,
    /// Recent context retained as a fraction of context window minus reserved
    /// output tokens. Defaults to `0.16`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retain_ratio: Option<f64>,
    /// Absolute recent-context budget; mutually exclusive with `retain_ratio`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retain_tokens: Option<u64>,
    /// Summary provider; set together with `summarization_model`, or inherit
    /// the conversation target.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summarization_provider: Option<String>,
    /// Summary model; set together with `summarization_provider`, or inherit
    /// the conversation target.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summarization_model: Option<String>,
    /// Provider generation cap for summarization. Defaults to resolved
    /// `headroom_tokens`; an explicit cap must be positive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    /// Extra attempts after the first compaction when pressure remains above
    /// threshold. Defaults to `1`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compaction_retries: Option<u64>,
    /// Maximum retries after canonical context overflow; `0` disables
    /// recovery. Defaults to `1`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_overflow_retries: Option<u64>,
}

/// Exact provider/model override merged over the default compaction policy.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelCompactPolicyConfig {
    /// Registered provider route to match.
    pub provider: String,
    /// Exact routed model id to match within `provider`.
    pub model: String,
    #[serde(flatten)]
    pub policy: CompactionPolicyConfig,
}

/// Basic compaction configuration with an optional exact-target policy table.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BasicCompactionConfig {
    #[serde(flatten)]
    pub policy: CompactionPolicyConfig,
    /// Exact provider/model overrides; duplicate targets fail plugin load.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub model_policies: Vec<ModelCompactPolicyConfig>,
    /// Enable automatic step-boundary pressure and overflow-recovery listeners.
    /// Defaults to `true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto: Option<bool>,
}

/// Exactly one validated retention form.  The struct keeps both optional fields
/// so its JSON representation remains the TypeScript shape rather than adding a
/// Rust-only discriminant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedRetention {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retain_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retain_tokens: Option<u64>,
}

impl ResolvedRetention {
    pub fn ratio(value: f64) -> Self {
        Self {
            retain_ratio: Some(value),
            retain_tokens: None,
        }
    }

    pub fn tokens(value: u64) -> Self {
        Self {
            retain_ratio: None,
            retain_tokens: Some(value),
        }
    }
}

/// Validated immutable config whose target-specific defaults remain unresolved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedConfig {
    pub threshold_ratio: f64,
    pub headroom_tokens: u64,
    #[serde(flatten)]
    pub retention: ResolvedRetention,
    pub summarization_provider: String,
    pub summarization_model: String,
    pub max_tokens: u64,
    pub compaction_retries: u64,
    pub max_overflow_retries: u64,
    #[serde(default)]
    pub model_policies: Vec<ModelCompactPolicyConfig>,
    pub auto: bool,
}

/// Exact provider/model route used by a request or a summary call.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteTarget {
    pub provider: String,
    pub model: String,
}

/// Fully merged policy for one routed conversation target, before capacity scaling.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedTargetPolicy {
    pub target: RouteTarget,
    pub threshold_ratio: f64,
    pub headroom_tokens: u64,
    #[serde(flatten)]
    pub retention: ResolvedRetention,
    pub summarization_provider: String,
    pub summarization_model: String,
    pub max_tokens: u64,
    pub compaction_retries: u64,
    pub max_overflow_retries: u64,
}

/// One routed model's concrete pressure and retention budget.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedCompactSpec {
    pub target: RouteTarget,
    /// Adapter-declared full window; token budgets below exclude reserved output tokens.
    pub context_window: u64,
    pub threshold_ratio: f64,
    pub threshold_tokens: u64,
    pub retain_tokens: u64,
    pub summarization_provider: String,
    pub summarization_model: String,
    pub max_tokens: u64,
    pub compaction_retries: u64,
    pub max_overflow_retries: u64,
}
