//! Migration unit `u032a`: basic replay-aware compaction backend.
//!
//! The unit implements the TypeOracle's load-time policy validation, exact
//! provider/model overrides, pressure budget scaling, tool-pairing-safe surface
//! selection, durable `compaction/start`/`summary`/`end` transaction semantics,
//! stream assembly, summary safety checks, and checkpoint framing.  Session,
//! token-meter, LLM-streaming, model-info, pruning, and agent-maintenance seams
//! are narrow documented facades so their owning crates can integrate without
//! weakening this unit's behavior.

pub mod config;
pub mod engine;
pub mod region;
pub mod session;
pub mod summarizer;
pub mod types;

pub use config::{
    ConfigError, DEFAULT_HEADROOM_TOKENS, DEFAULT_RETAIN_RATIO, DEFAULT_THRESHOLD_RATIO,
    TargetPressureConfigError, resolve_compact_spec, resolve_config, resolve_config_value,
    resolve_target_policy,
};
pub use engine::{
    BasicCompactionEngine, CompactionTrigger, ModelContextInfo, ModelInfoProvider,
    StaticModelInfoProvider, ToolResultPruner,
};
pub use region::{
    CompactionError, CompactionResult, CompactionStability, CompactionSummarizer,
    CompactionTransactionOptions, CompactionTransactionResult, ManualCompactionError,
    ManualCompactionErrorCode, RegionDependencies, ShadowedRange, SummaryRecovery,
    answered_route_apply, assert_no_active_compaction, compact_surface_region,
    select_compactable_range,
};
pub use session::{
    CommandId, CompactionId, EpochHeader, HeuristicTokenMeter, RequestConfig, Session,
    SessionEvent, SessionSeq, SurfaceOp, TokenMeasurement, TokenMeter,
    TokenNode, compact_checkpoint_source, create_user_message, is_compact_checkpoint_source,
    is_surface_eligible_type, tool_pairing_balanced_after, tool_pairing_balanced_before,
};
pub use summarizer::{
    BlockAssembler, CHECKPOINT_PREAMBLE, COMPACTION_INSTRUCTION, CancellationToken, ContentBlock,
    FinishReason, GenerateOptions, HarnessError, LlmStreamProvider, Message, SUMMARY_CLOSE_TAG,
    SUMMARY_OPEN_TAG, StreamChunk, SummarizationInput, SummaryResult, SummaryRoute, TokenUsage,
    frame_summary, summarize_with_llm, summary_text,
};
pub use types::{
    BasicCompactionConfig, CompactionPolicyConfig, ModelCompactPolicyConfig, ResolvedCompactSpec,
    ResolvedConfig, ResolvedRetention, ResolvedTargetPolicy, RouteTarget,
};
