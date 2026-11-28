//! Migration unit `u102a`: declarative agent preset row.
//!
//! The row preserves child plugin expressions until their own plugins activate
//! and registers its definition with the agent-preset registry at service-init
//! time. This leaf unit supplies validation, defaults, lifecycle ordering, and
//! the exact decoration template bytes; the registry owner supplies storage.

use dsh_prelude::serde_json::Value;

/// Registry service injection required by this row.
pub const INJECT: [&str; 1] = ["agentPresets"];
/// Marker equivalent to `EntryGroup.key = true`: child expressions remain lazy.
pub const PRESERVES_ENTRY_GROUP: bool = true;

/// Definition submitted to the preset registry.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentPresetDefinition {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub order: Option<f64>,
    /// Raw Loader entry-list values. They intentionally remain uninterpreted
    /// here so `!!js` compatibility and per-plugin schemas stay with their owners.
    pub plugins: Vec<Value>,
}

/// Validate the portable shape enforced by the row schema. Cordis continues
/// to own individual plugin schemas; this row validates only the envelope.
pub fn validate_definition(value: &Value) -> Result<AgentPresetDefinition, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "agent-preset config must be an object".to_owned())?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "agent-preset config requires string field `id`".to_owned())?
        .to_owned();
    if id.is_empty() {
        return Err("agent-preset config requires string field `id`".to_owned());
    }
    let plugins = object
        .get("plugins")
        .and_then(Value::as_array)
        .ok_or_else(|| "agent-preset config requires array field `plugins`".to_owned())?
        .clone();
    let optional_string = |name: &str| -> Result<Option<String>, String> {
        match object.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(value)) => Ok(Some(value.clone())),
            _ => Err(format!(
                "agent-preset config field `{name}` must be a string"
            )),
        }
    };
    let order = match object.get("order") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_f64()
                .ok_or_else(|| "agent-preset config field `order` must be a number".to_owned())?,
        ),
    };
    Ok(AgentPresetDefinition {
        id,
        name: optional_string("name")?,
        description: optional_string("description")?,
        order,
        plugins,
    })
}

/// Service-init lifecycle state. The registry registration is yielded exactly
/// once and its disposer is retained for plugin teardown.
#[derive(Clone, Debug, PartialEq)]
pub enum AgentPresetLifecycle {
    Pending(AgentPresetDefinition),
    Registered(AgentPresetDefinition),
    Disposed,
}

impl AgentPresetLifecycle {
    pub fn new(definition: AgentPresetDefinition) -> Self {
        Self::Pending(definition)
    }

    /// Mark service initialization complete.
    pub fn mark_registered(&mut self) -> Option<AgentPresetDefinition> {
        match self {
            Self::Pending(definition) => {
                let definition = definition.clone();
                *self = Self::Registered(definition.clone());
                Some(definition)
            }
            Self::Registered(_) | Self::Disposed => None,
        }
    }

    /// Dispose idempotently. A row that never completed init has no registry
    /// registration to withdraw.
    pub fn dispose(&mut self) -> bool {
        let was_registered = matches!(self, Self::Registered(_));
        *self = Self::Disposed;
        was_registered
    }
}

/// Exact legacy JavaScript decoration template client half. It is retained as
/// data for the narrow JS compatibility bridge; the native product UI does not
/// execute it as product UI code.
pub const DOC_DECORATION_CLIENT_JS: &str = r#"window.__ModuleLoader__.load({
  id: '@local/my-decoration',
  factory(require) {
    const React = require('react');
    const h = React.createElement;
    function Decoration() {
      return h('svg', {
        viewBox: '0 0 64 64', width: 48, height: 48,
        'aria-hidden': true,
        style: { display: 'block', pointerEvents: 'none' },
      }, h('circle', { cx: 32, cy: 32, r: 24, fill: '#247bbf' }));
    }
    return {
      inject: ['slots'],
      apply(ctx) {
        ctx.slots.inject('conversation.composer.dock', () => ctx.slots.register({
          name: 'conversation.composer.dock', id: 'my-decoration', order: 5,
        }, Decoration));
      },
    };
  },
});
"#;

/// Host half of the decoration bundle; rendering belongs to the client module.
pub const DOC_DECORATION_INDEX_JS: &str = "/** Host half of the decoration bundle; the Client module owns the rendering. */\nexport function apply() {}\n";

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::json;

    use super::*;

    #[test]
    fn envelope_requires_id_and_plugins() {
        assert!(validate_definition(&json!({"plugins":[]})).is_err());
        assert!(validate_definition(&json!({"id":"x"})).is_err());
        let definition = validate_definition(&json!({"id":"x","plugins":[]})).unwrap();
        assert_eq!(definition.id, "x");
    }

    #[test]
    fn registration_init_is_once_and_disposal_idempotent() {
        let definition = validate_definition(&json!({"id":"x","plugins":[]})).unwrap();
        let mut lifecycle = AgentPresetLifecycle::new(definition);
        assert!(lifecycle.mark_registered().is_some());
        assert!(lifecycle.mark_registered().is_none());
        assert!(lifecycle.dispose());
        assert!(!lifecycle.dispose());
    }
}
