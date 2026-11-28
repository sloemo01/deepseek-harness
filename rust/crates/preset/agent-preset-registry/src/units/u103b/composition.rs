//! Composition-row inventory from declarations or activated revisions.

use dsh_prelude::serde_json::Value;

use crate::units::u103b::definition::entry_list_problem;

/// Effective enablement of one composition row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompositionRowEnablement {
    Enabled,
    Disabled,
    /// A `!!js` expression could not be evaluated outside a mount.
    Conditional,
}

/// Cordis root-fiber state, with the vendored numeric ordering preserved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FiberState {
    Pending = 0,
    Loading = 1,
    Active = 2,
    Failed = 3,
    Disposed = 4,
    Unloading = 5,
}

/// One plugin row a preset composition names.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentPresetCompositionRow {
    pub entry_id: Option<String>,
    pub module_name: String,
    pub enabled: CompositionRowEnablement,
    pub condition: Option<String>,
    pub fiber_state: Option<FiberState>,
}

/// One preset's roster identity beside its rows.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentPresetComposition {
    pub id: String,
    pub name: Option<String>,
    pub is_default: bool,
    pub broken: Option<String>,
    pub rows: Vec<AgentPresetCompositionRow>,
}

/// Active module reference and isolation data for one retained revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveCompositionModule {
    pub module_name: String,
    pub base_url: Option<String>,
    pub use_host_base: bool,
}

/// Inspection payload for one retained preset revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentPresetInspection {
    pub id: String,
    pub modules: Vec<ActiveCompositionModule>,
    pub leaked_services: Vec<String>,
}

fn js_expr(value: &Value) -> Option<&str> {
    value
        .as_object()
        .and_then(|object| object.get("__jsExpr"))
        .and_then(Value::as_str)
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn disabled_contribution(
    value: Option<&Value>,
    evaluate_expression: &mut dyn FnMut(&str) -> Result<Value, String>,
) -> CompositionRowEnablement {
    match value {
        None => CompositionRowEnablement::Enabled,
        Some(value) => {
            if let Some(expression) = js_expr(value) {
                match evaluate_expression(expression) {
                    Ok(result) => {
                        if truthy(&result) {
                            CompositionRowEnablement::Disabled
                        } else {
                            CompositionRowEnablement::Enabled
                        }
                    }
                    Err(_) => CompositionRowEnablement::Conditional,
                }
            } else if truthy(value) {
                CompositionRowEnablement::Disabled
            } else {
                CompositionRowEnablement::Enabled
            }
        }
    }
}

fn combine_disabled(
    outer: CompositionRowEnablement,
    own: CompositionRowEnablement,
) -> CompositionRowEnablement {
    use CompositionRowEnablement::{Conditional, Disabled, Enabled};
    if outer == Disabled || own == Disabled {
        Disabled
    } else if outer == Conditional || own == Conditional {
        Conditional
    } else {
        Enabled
    }
}

fn flatten_rows(
    rows: &[Value],
    outer_disabled: CompositionRowEnablement,
    evaluate_expression: &mut dyn FnMut(&str) -> Result<Value, String>,
    found: &mut Vec<AgentPresetCompositionRow>,
) {
    for row in rows {
        let Some(object) = row.as_object() else {
            continue;
        };
        let own = disabled_contribution(object.get("disabled"), evaluate_expression);
        let disabled = combine_disabled(outer_disabled, own);
        if object.get("group").and_then(Value::as_bool) == Some(true) {
            if let Some(config) = object.get("config").and_then(Value::as_array) {
                flatten_rows(config, disabled, evaluate_expression, found);
            }
            continue;
        }
        let module_name = object
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let entry_id = object
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        let condition = object.get("disabled").and_then(js_expr).map(str::to_owned);
        found.push(AgentPresetCompositionRow {
            entry_id,
            module_name,
            enabled: disabled,
            condition,
            fiber_state: None,
        });
    }
}

/// Result of reading a declared composition before activation.
#[derive(Clone, Debug, PartialEq)]
pub enum DefinitionComposition {
    Rows(Vec<AgentPresetCompositionRow>),
    Broken(String),
}

/// Flatten declared child plugins for diagnostics. The evaluator is the same
/// context-sensitive `!!js` evaluator the Loader would use at mount time; a
/// refusal makes the row conditional rather than guessing.
pub fn definition_composition(
    rows: &Value,
    mut evaluate_expression: impl FnMut(&str) -> Result<Value, String>,
) -> DefinitionComposition {
    if let Some(problem) = entry_list_problem(rows, "") {
        return DefinitionComposition::Broken(problem);
    }
    let mut found = Vec::new();
    flatten_rows(
        rows.as_array().map_or(&[], Vec::as_slice),
        CompositionRowEnablement::Enabled,
        &mut evaluate_expression,
        &mut found,
    );
    DefinitionComposition::Rows(found)
}

/// Declarative flattened rows when no evaluator is available. All `!!js`
/// decisions remain conditional, matching inactive-definition inspection.
pub fn inactive_definition_composition(rows: &Value) -> DefinitionComposition {
    definition_composition(rows, |_| Err("Inactive definition".to_owned()))
}

/// Detached representation of one live Loader entry supplied by integration.
#[derive(Clone, Debug, PartialEq)]
pub struct MountedEntry {
    pub entry_id: String,
    pub module_name: String,
    pub group: bool,
    pub disabled: bool,
    pub condition: Option<String>,
    pub fiber_state: Option<FiberState>,
    pub base_url: Option<String>,
    pub use_host_base: bool,
}

/// Plugin rows of one live standing composition, in Loader-entry order.
pub fn mounted_composition_rows(entries: &[MountedEntry]) -> Vec<AgentPresetCompositionRow> {
    entries
        .iter()
        .filter(|entry| !entry.group)
        .map(|entry| AgentPresetCompositionRow {
            entry_id: Some(entry.entry_id.clone()),
            module_name: entry.module_name.clone(),
            enabled: if entry.disabled {
                CompositionRowEnablement::Disabled
            } else {
                CompositionRowEnablement::Enabled
            },
            condition: entry.condition.clone(),
            fiber_state: entry.fiber_state,
        })
        .collect()
}

/// Active module references for a retained revision.
pub fn active_composition_modules(entries: &[MountedEntry]) -> Vec<ActiveCompositionModule> {
    entries
        .iter()
        .filter(|entry| {
            !entry.group && !entry.disabled && entry.fiber_state == Some(FiberState::Active)
        })
        .map(|entry| ActiveCompositionModule {
            module_name: entry.module_name.clone(),
            base_url: entry.base_url.clone(),
            use_host_base: entry.use_host_base,
        })
        .collect()
}

/// Rows that did not reach a usable state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowAudit {
    pub failed: Vec<String>,
    pub pending: Vec<String>,
}

impl RowAudit {
    pub fn diagnostic(&self) -> Option<String> {
        let lines = self
            .failed
            .iter()
            .chain(self.pending.iter())
            .cloned()
            .collect::<Vec<_>>();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

/// Render a mount failure branch tree exactly as one-line-per-cause detail.
pub fn mount_detail(message: &str, branches: &[String]) -> String {
    if branches.is_empty() {
        return message.to_owned();
    }
    let mut output = message.to_owned();
    for branch in branches {
        output.push_str("\n- ");
        output.push_str(&branch.replace('\n', "\n  "));
    }
    output
}

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::json;

    use super::*;

    #[test]
    fn group_disabled_state_is_inherited() {
        let rows = json!([{"name":"group","group":true,"disabled":true,"config":[{"name":"a"}]}]);
        let DefinitionComposition::Rows(rows) = inactive_definition_composition(&rows) else {
            panic!("expected rows")
        };
        assert_eq!(rows[0].enabled, CompositionRowEnablement::Disabled);
    }

    #[test]
    fn unevaluated_js_is_conditional() {
        let rows = json!([{"name":"a","disabled":{"__jsExpr":"ctx.flag"}}]);
        let DefinitionComposition::Rows(rows) = inactive_definition_composition(&rows) else {
            panic!("expected rows")
        };
        assert_eq!(rows[0].enabled, CompositionRowEnablement::Conditional);
        assert_eq!(rows[0].condition.as_deref(), Some("ctx.flag"));
    }

    #[test]
    fn active_modules_exclude_disabled_and_inactive() {
        let entries = vec![
            MountedEntry {
                entry_id: "a".into(),
                module_name: "a".into(),
                group: false,
                disabled: false,
                condition: None,
                fiber_state: Some(FiberState::Active),
                base_url: None,
                use_host_base: true,
            },
            MountedEntry {
                entry_id: "b".into(),
                module_name: "b".into(),
                group: false,
                disabled: true,
                condition: None,
                fiber_state: Some(FiberState::Active),
                base_url: None,
                use_host_base: true,
            },
        ];
        let modules = active_composition_modules(&entries);
        assert_eq!(modules.len(), 1);
        assert_eq!(modules[0].module_name, "a");
    }
}
