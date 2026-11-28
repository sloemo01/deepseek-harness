//! Migration unit `u090b`: token estimates, positional surface folds, route pricing,
//! measurement replay, scalar projections, and exact turn usage.
//!
//! Ported from `packages/llm/token-meter/src`. The pure behavior is complete and
//! platform-neutral; cordis registration and Session object adaptation remain host
//! integration seams outside this isolated ownership unit.

pub mod estimate;
pub mod event;
pub mod measurement;
pub mod meter;
pub mod projections;
pub mod route;
pub mod surface;
pub mod turn_usage;

pub use estimate::{
    BLOCK_OVERHEAD, CHARS_PER_TOKEN, ROLE_OVERHEAD, estimate_content, estimate_message,
    estimate_structural_block, estimate_system_message, estimate_tools_schema_tokens,
    estimate_tools_tokens, js_string_len,
};
pub use event::{
    EpochAdapterDefaults, EpochHeader, MAX_SAFE_INTEGER, SessionLogOffset, SessionSeq, SurfaceOp,
    TokenMeterEvent, assemble_stream_blocks, canonical_header, canonical_header_value,
    derive_event_message, format_js_number, header_equals, is_surface_eligible_type,
    is_surface_event, json_safe_u64, last_stream_chunk_value, optional_header_equals,
    stream_usage_value, usage_of_event,
};
pub use measurement::{
    MeasurementAnchor, MeasurementProjectionDefinition, MeasurementState, StepCoordinates,
    advance_measurement, apply_measurement_projection, validate_measurement_state,
};
pub use meter::{
    FileTextResolver, ImagePricingResolver, ReplayState, TokenMeasurement,
    TokenMeasurementBaseline, TokenMeter, TokenMeterConfig, empty_config, file_text_resolver,
    fixed_image_pricing_resolver, image_pricing, usage_tokens, validate_config_keys,
};
pub use projections::{
    BreakdownClaim, ContextBreakdownProjection, ContextBreakdownProjectionDefinition,
    ContextBreakdownState, ContextPressureProjection, ContextPressureProjectionDefinition,
    ContextPressureState, ShadowPriceClaim, SurfaceTokensFold, SystemTokenNode,
    TokenUsageProjection, TokenUsageProjectionDefinition, TokenUsageState,
    apply_context_breakdown_projection, apply_context_pressure_projection,
    apply_token_usage_projection, context_pressure_view, fold_surface_projection,
    validate_context_breakdown_state, validate_context_breakdown_view,
    validate_context_pressure_state, validate_context_pressure_view, validate_token_usage_state,
    validate_token_usage_view,
};
pub use route::{FileTextProjection, ImagePricing, PricedSurface, price_surface};
pub use surface::{
    MeterImageBlock, MeterSurfaceNode, SurfaceCommitTarget, SurfaceTokenPlan, TokenSurfaceNode,
    analyze_node, commit_surface_tokens, plan_surface_tokens,
};
pub use turn_usage::{TurnTokenUsage, TurnTokenUsageRoute, derive_turn_token_usage};

/// Compatibility alias used by the first shallow migration pass.
pub type SurfaceTokenNode = TokenSurfaceNode;
/// Compatibility alias for the oracle's public cumulative-usage projection vocabulary.
pub type UsageProjection = TokenUsageProjection;
