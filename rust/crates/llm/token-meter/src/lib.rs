//! Rust migration crate for `packages/llm/token-meter`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod breakdown_projection;
pub mod estimate;
pub mod pressure_projection;
mod replay_tests;
pub mod surface_projection;
pub mod units;
pub mod usage_projection;

/// Register the token-meter projection units on the composition-owned
/// Session projection runtime.
///
/// The token-meter crate depends on the projection contract, so the central
/// crate cannot depend back on these units without a cycle. This explicit
/// adapter is the composition seam: it adapts the canonical unit objects onto
/// the runtime's closure-shaped compatibility registration without moving or
/// duplicating their folds.
pub fn register_token_meter_projections(
    runtime: &dsh_session_session_projection::integration::SessionProjectionRuntime,
) -> Result<Vec<String>, String> {
    use dsh_session_session_projection::units::u038a::{ProjectionDefinition, ProjectionWire};

    let mut keys = Vec::new();
    for unit in [
        usage_projection::token_usage_projection_definition(),
        pressure_projection::context_pressure_projection_definition(),
        breakdown_projection::context_breakdown_projection_definition(),
    ] {
        let key = unit.id().to_owned();
        let init_unit = unit.clone();
        let apply_unit = unit.clone();
        let wire_unit = unit.clone();
        let wire_summary = wire_unit.wire_summary();
        let definition = ProjectionDefinition {
            key: key.clone(),
            init: Box::new(move |header, inherited| init_unit.init(header, inherited)),
            apply: Box::new(move |state, event| apply_unit.apply(state, event)),
            wire: wire_unit.has_wire_view().then(|| ProjectionWire {
                view: Box::new(move |state| {
                    wire_unit
                        .wire_view(state)
                        .unwrap_or(serde_json::Value::Null)
                }),
                summary: wire_summary,
            }),
            state_version: u64::from(unit.version()),
        };
        keys.push(runtime.register(definition)?.key);
    }
    Ok(keys)
}
