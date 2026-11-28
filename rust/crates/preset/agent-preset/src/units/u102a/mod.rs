//! Cordis plugin for declarative agent preset definitions.

use dsh_cordis::{Context, Plugin};
use dsh_prelude::{
    anyhow::{Result, anyhow, bail},
    async_trait,
    serde_json::{self, Map, Value},
};
use dsh_preset_agent_preset_registry::units::u103b::{Definition, Registry, SERVICE};
use dsh_vendor_loader::units::u101b::NativeFactory;
use std::sync::Arc;

/// Service injection declared by the TypeScript plugin.
pub const INJECT: [&str; 1] = [SERVICE];

/// Whether child loader expressions remain deferred to their own activations.
pub const PRESERVES_ENTRY_GROUP: bool = true;

/// Definition submitted to the preset registry.
pub type Config = Definition;

fn js_number_display(value: &serde_json::Number) -> String {
    if let Some(value) = value.as_u64() {
        return value.to_string();
    }
    if let Some(value) = value.as_i64() {
        return value.to_string();
    }
    if let Some(value) = value.as_f64() {
        if value == 0.0 {
            return "0".to_owned();
        }
        if value.fract() == 0.0 && value.abs() < 1e21 {
            return format!("{value:.0}");
        }
    }
    value.to_string()
}

fn js_display_in_array(value: &Value) -> String {
    match value {
        // Array.prototype.toString renders null and undefined as empty items.
        Value::Null => String::new(),
        Value::Array(values) => values
            .iter()
            .map(js_display_in_array)
            .collect::<Vec<_>>()
            .join(","),
        _ => js_display(value),
    }
}

fn js_display(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => js_number_display(value),
        Value::String(value) => value.clone(),
        Value::Array(values) => values
            .iter()
            .map(js_display_in_array)
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

fn validate_string(object: &Map<String, Value>, key: &str, required: bool) -> Result<()> {
    match object.get(key) {
        None | Some(Value::Null) if required => {
            bail!("$.{key} missing required value")
        }
        None | Some(Value::Null) | Some(Value::String(_)) => Ok(()),
        Some(value) => bail!(
            "$.{key} expected string but got {actual}",
            actual = js_display(value)
        ),
    }
}

/// Validate the envelope enforced by the TypeScript row schema. Individual
/// child rows stay uninterpreted because Cordis owns their plugin schemas.
fn validate_config(value: &Value) -> Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("expected object but got {}", js_display(value)))?;
    validate_string(object, "id", true)?;
    validate_string(object, "name", false)?;
    validate_string(object, "description", false)?;
    match object.get("order") {
        None | Some(Value::Null) | Some(Value::Number(_)) => {}
        Some(value) => bail!(
            "$.order expected number but got {actual}",
            actual = js_display(value)
        ),
    }
    match object.get("plugins") {
        None | Some(Value::Null) => bail!("$.plugins missing required value"),
        Some(Value::Array(_)) => Ok(()),
        Some(value) => bail!(
            "$.plugins expected array but got {actual}",
            actual = js_display(value)
        ),
    }
}

fn parse_config(config: Value) -> Result<Definition> {
    // Schemastery objects have an implicit `{}` fallback for nullable input.
    let config = if config.is_null() {
        Value::Object(Map::new())
    } else {
        config
    };
    validate_config(&config)?;
    Ok(serde_json::from_value(config)?)
}

/// Reduce an effective config with the inherited Schemastery `simplify` rules.
///
/// Unknown object keys and nullable optional fields drop out during validation
/// or simplification. `plugins` also drops out when empty because array schemas
/// carry an implicit empty-list default; nonempty child rows remain unevaluated
/// values owned by their eventual plugins.
pub fn simplify_config(config: &Config) -> Value {
    let mut result = Map::new();
    result.insert("id".to_owned(), Value::String(config.id.clone()));
    if let Some(name) = &config.name {
        result.insert("name".to_owned(), Value::String(name.clone()));
    }
    if let Some(description) = &config.description {
        result.insert("description".to_owned(), Value::String(description.clone()));
    }
    if let Some(order) = config.order {
        result.insert("order".to_owned(), serde_json::json!(order));
    }
    if config
        .plugins
        .as_array()
        .is_some_and(|rows| !rows.is_empty())
    {
        result.insert("plugins".to_owned(), config.plugins.clone());
    }
    Value::Object(result)
}

pub struct Factory([String; 1]);

impl Default for Factory {
    fn default() -> Self {
        Self([SERVICE.to_owned()])
    }
}

impl NativeFactory for Factory {
    fn required_services(&self) -> &[String] {
        &self.0
    }
    fn defers_config_interpolation(&self) -> bool {
        true
    }
    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(AgentPreset(parse_config(config)?)))
    }
}

pub struct AgentPreset(pub Definition);

#[async_trait]
impl Plugin for AgentPreset {
    fn name(&self) -> &'static str {
        "agent-preset"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        let registry = ctx
            .get::<Registry>(SERVICE)
            .ok_or_else(|| anyhow!("agentPresets service is unavailable"))?;
        registry.register(ctx, self.0.clone()).await
    }
}

/// Exact legacy JavaScript decoration template client half. It is retained as
/// data for the compatibility template catalog; the native product UI does not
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
pub const DOC_DECORATION_INDEX_JS: &str = concat!(
    "/** Host half of the decoration bundle; the Client module owns the rendering. */\n",
    "export function apply() {}\n"
);

/// Host entry of the decoration template. Its complete TypeScript behavior is
/// this no-op because the client half owns rendering.
pub fn apply() {}

/// Circle geometry in the decoration template's SVG image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecorationCircle {
    pub cx: u32,
    pub cy: u32,
    pub r: u32,
    pub fill: &'static str,
}

/// Platform-neutral presentation facts of the decoration template's SVG node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecorationSvg {
    pub view_box: &'static str,
    pub width: u32,
    pub height: u32,
    pub aria_hidden: bool,
    pub display_block: bool,
    pub pointer_events_none: bool,
    pub circle: DecorationCircle,
}

/// The decoration image exactly as specified by the template client.
pub const DOC_DECORATION_SVG: DecorationSvg = DecorationSvg {
    view_box: "0 0 64 64",
    width: 48,
    height: 48,
    aria_hidden: true,
    display_block: true,
    pointer_events_none: true,
    circle: DecorationCircle {
        cx: 32,
        cy: 32,
        r: 24,
        fill: "#247bbf",
    },
};

/// Platform-neutral client contribution declared by the decoration template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecorationContribution {
    pub module_id: &'static str,
    pub injected_service: &'static str,
    pub slot: &'static str,
    pub registration_id: &'static str,
    pub order: i32,
    pub svg: DecorationSvg,
}

/// The slot contribution made when the template client activates.
pub const DOC_DECORATION_CONTRIBUTION: DecorationContribution = DecorationContribution {
    module_id: "@local/my-decoration",
    injected_service: "slots",
    slot: "conversation.composer.dock",
    registration_id: "my-decoration",
    order: 5,
    svg: DOC_DECORATION_SVG,
};

/// Complete platform-neutral record of the copyable decoration template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecorationTemplate {
    pub host_source: &'static str,
    pub client_source: &'static str,
    pub contribution: DecorationContribution,
}

/// The decoration template bytes and activation contract together.
pub const DOC_DECORATION_TEMPLATE: DecorationTemplate = DecorationTemplate {
    host_source: DOC_DECORATION_INDEX_JS,
    client_source: DOC_DECORATION_CLIENT_JS,
    contribution: DOC_DECORATION_CONTRIBUTION,
};

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    use dsh_preset_agent_preset_registry::units::u103b::{
        MountedPreset, PresetMounter, RegistryPlugin,
    };

    fn valid_config() -> Value {
        json!({
            "id": "standard",
            "name": "Standard",
            "description": "Standard tools",
            "order": 1,
            "plugins": [{"name": "persona", "config": {"prefix": "!!js ordinal"}}],
        })
    }

    #[test]
    fn config_alias_validates_the_schema_envelope_without_interpolating_children() {
        let definition = parse_config(valid_config()).unwrap();
        assert_eq!(definition.id, "standard");
        assert_eq!(definition.name.as_deref(), Some("Standard"));
        assert_eq!(definition.description.as_deref(), Some("Standard tools"));
        assert_eq!(definition.order, Some(1.0));
        assert_eq!(definition.plugins[0]["config"]["prefix"], "!!js ordinal");
    }

    #[test]
    fn config_validation_follows_field_order_and_rejects_non_array_plugins() {
        assert_eq!(
            parse_config(json!({"plugins": []}))
                .unwrap_err()
                .to_string(),
            "$.id missing required value"
        );
        assert_eq!(
            parse_config(json!({"id": "x"})).unwrap_err().to_string(),
            "$.plugins missing required value"
        );
        assert_eq!(
            parse_config(json!({"id": "x", "plugins": {}}))
                .unwrap_err()
                .to_string(),
            "$.plugins expected array but got [object Object]"
        );
        assert_eq!(
            parse_config(json!({"id": "x", "name": 4, "plugins": []}))
                .unwrap_err()
                .to_string(),
            "$.name expected string but got 4"
        );
    }

    #[test]
    fn nullable_config_and_optional_fields_follow_schemastery_nullability() {
        assert_eq!(
            parse_config(Value::Null).unwrap_err().to_string(),
            "$.id missing required value"
        );
        let definition = parse_config(json!({
            "id": "x",
            "name": null,
            "description": null,
            "order": null,
            "plugins": [null, 1, {}],
        }))
        .unwrap();
        assert_eq!(definition.name, None);
        assert_eq!(definition.description, None);
        assert_eq!(definition.order, None);
        assert_eq!(definition.plugins.as_array().unwrap().len(), 3);
    }

    #[test]
    fn simplify_drops_defaults_and_nullable_optional_fields() {
        let definition = parse_config(json!({"id": "x", "plugins": [], "extra": 1})).unwrap();
        assert_eq!(simplify_config(&definition), json!({"id": "x"}));
        let definition = parse_config(json!({
            "id": "x",
            "name": null,
            "description": null,
            "order": null,
            "plugins": [null, 1, {"name": "child"}],
        }))
        .unwrap();
        assert_eq!(
            simplify_config(&definition),
            json!({"id": "x", "plugins": [null, 1, {"name": "child"}]})
        );
    }

    #[test]
    fn factory_declares_service_injection_and_defers_child_interpolation() {
        let factory = Factory::default();
        assert_eq!(factory.required_services(), &[SERVICE.to_owned()]);
        assert_eq!(INJECT, [SERVICE]);
        assert!(PRESERVES_ENTRY_GROUP);
        assert!(factory.defers_config_interpolation());
        let error = factory
            .create(json!({"id": "x", "plugins": "rows"}))
            .err()
            .expect("invalid config");
        assert_eq!(error.to_string(), "$.plugins expected array but got rows");
    }

    struct ImmediateMounter;

    #[async_trait]
    impl PresetMounter for ImmediateMounter {
        async fn mount(&self, _: &Context, _: &Definition) -> Result<Arc<dyn MountedPreset>> {
            Ok(Arc::new(Mounted))
        }
    }

    struct Mounted;

    #[async_trait]
    impl MountedPreset for Mounted {
        async fn diagnostic(&self) -> Option<String> {
            None
        }
        async fn bind(&self, _: &Context) -> Result<()> {
            Ok(())
        }
        async fn dispose(&self) {}
    }

    #[test]
    fn plugin_registers_its_definition_and_unregisters_at_teardown() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let registry = Arc::new(Registry::new(
                Arc::new(ImmediateMounter),
                "standard".into(),
                None,
            ));
            let provider = RegistryPlugin(registry.clone());
            let mut runtime = dsh_cordis::Runtime::new();
            runtime.mount(&provider).await.unwrap();
            let preset = AgentPreset(parse_config(valid_config()).unwrap());
            runtime.mount(&preset).await.unwrap();
            let roster = registry.roster().await;
            assert_eq!(roster.len(), 1);
            assert_eq!(roster[0].id, "standard");
            assert!(roster[0].broken.is_none());
            runtime.shutdown().await;
            assert!(registry.roster().await.is_empty());
        });
    }

    #[test]
    fn decoration_template_bytes_and_semantics_match_the_shipped_source() {
        assert_eq!(DOC_DECORATION_CLIENT_JS.len(), 686);
        assert!(DOC_DECORATION_CLIENT_JS.ends_with("});\n"));
        assert!(DOC_DECORATION_CLIENT_JS.contains("viewBox: '0 0 64 64', width: 48, height: 48"));
        assert_eq!(DOC_DECORATION_INDEX_JS.len(), 108);
        assert!(DOC_DECORATION_INDEX_JS.ends_with("export function apply() {}\n"));
        apply();

        assert_eq!(
            DOC_DECORATION_CONTRIBUTION.module_id,
            "@local/my-decoration"
        );
        assert_eq!(DOC_DECORATION_CONTRIBUTION.injected_service, "slots");
        assert_eq!(
            DOC_DECORATION_CONTRIBUTION.slot,
            "conversation.composer.dock"
        );
        assert_eq!(DOC_DECORATION_CONTRIBUTION.registration_id, "my-decoration");
        assert_eq!(DOC_DECORATION_CONTRIBUTION.order, 5);
        assert_eq!(DOC_DECORATION_TEMPLATE.host_source, DOC_DECORATION_INDEX_JS);
        assert_eq!(
            DOC_DECORATION_TEMPLATE.client_source,
            DOC_DECORATION_CLIENT_JS
        );
        assert_eq!(
            DOC_DECORATION_TEMPLATE.contribution,
            DOC_DECORATION_CONTRIBUTION
        );
        assert_eq!(DOC_DECORATION_SVG.view_box, "0 0 64 64");
        assert_eq!(
            (DOC_DECORATION_SVG.width, DOC_DECORATION_SVG.height),
            (48, 48)
        );
        assert!(DOC_DECORATION_SVG.aria_hidden);
        assert!(DOC_DECORATION_SVG.display_block);
        assert!(DOC_DECORATION_SVG.pointer_events_none);
        assert_eq!(
            DOC_DECORATION_SVG.circle,
            DecorationCircle {
                cx: 32,
                cy: 32,
                r: 24,
                fill: "#247bbf",
            }
        );
    }
}
