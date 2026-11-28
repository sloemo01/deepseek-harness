//! Persona overrides composed as scoped system prompt sections.

use dsh_cordis::{Context, Plugin};
use dsh_prelude::{
    anyhow::{Result, anyhow},
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::{self, Value},
};
use dsh_vendor_loader::units::u101b::NativeFactory;
use std::sync::Arc;

pub const NAME: &str = "persona";
pub const PERSONA_PREFIX_SECTION: &str = "deployment:persona-prefix";
pub const PERSONA_SUFFIX_SECTION: &str = "deployment:persona-suffix";
/// Numeric order resolved by `DEPLOYMENT_PERSONA_PREFIX` in the system-prompt order table.
pub const PERSONA_PREFIX_ORDER: i64 = 0;
/// Numeric order resolved by `DEPLOYMENT_PERSONA_SUFFIX` in the system-prompt order table.
pub const PERSONA_SUFFIX_ORDER: i64 = 10200;
pub const SERVICE: &str = "systemPrompt";
pub const INJECT: [&str; 1] = [SERVICE];

/// Plugin config as accepted by the TypeScript function's public interface.
///
/// Optional fields remain optional for direct callers, mirroring the TypeScript
/// interface and its nullish-defaulting `apply` implementation. The native
/// factory uses [`validate_config`], whose Schemastery-compatible normalization
/// materializes the schema defaults as `Some` values before plugin activation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub prefix: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complete: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_runtime_context: Option<bool>,
    /// Non-declared keys preserved by Schemastery's non-strict object resolver.
    /// The persona row does not interpret them, but retaining them keeps the
    /// validated config value faithful to the TypeScript runtime object.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

fn invalid_config(message: &str, path: Option<&str>) -> dsh_prelude::anyhow::Error {
    match path {
        Some(path) => anyhow!("invalid config:\n  - {message} (at {path})"),
        None => anyhow!("invalid config:\n  - {message}"),
    }
}

fn js_array_text(values: &[Value]) -> String {
    values
        .iter()
        .map(|value| match value {
            Value::Null => String::new(),
            _ => js_text(value),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Format JSON input the way JavaScript's template-string coercion formats it
/// in Schemastery validation messages.
fn js_text(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.clone(),
        Value::Array(values) => js_array_text(values),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

fn invalid_type(kind: &str, value: &Value, path: &str) -> dsh_prelude::anyhow::Error {
    invalid_config(
        &format!("expected {kind} but got {}", js_text(value)),
        Some(path),
    )
}

fn required_string(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> std::result::Result<String, dsh_prelude::anyhow::Error> {
    match object.get(key) {
        None | Some(Value::Null) => Err(invalid_config("missing required value", Some(key))),
        Some(Value::String(value)) => Ok(value.clone()),
        Some(value) => Err(invalid_type("string", value, key)),
    }
}

fn defaulted_string(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> std::result::Result<String, dsh_prelude::anyhow::Error> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(value)) => Ok(value.clone()),
        Some(value) => Err(invalid_type("string", value, key)),
    }
}

fn defaulted_bool(
    object: &serde_json::Map<String, Value>,
    key: &str,
    default: bool,
) -> std::result::Result<bool, dsh_prelude::anyhow::Error> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(value) => Err(invalid_type("boolean", value, key)),
    }
}

/// Validate and normalize one persona row with the same field semantics as the
/// exported TypeScript Schemastery `Config` object.
///
/// Unknown object keys are accepted and retained in [`Config::extra`], matching
/// the non-strict object resolver. Validation failures use the Cordis
/// `ValidationError` message format because those messages surface in loader
/// diagnostics.
pub fn validate_config(value: &Value) -> Result<Config> {
    let Value::Object(object) = value else {
        return Err(invalid_config(
            &format!("expected object but got {}", js_text(value)),
            None,
        ));
    };
    let extra = object
        .iter()
        .filter(|(key, _)| {
            !matches!(
                key.as_str(),
                "prefix" | "suffix" | "complete" | "includeRuntimeContext"
            )
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Ok(Config {
        prefix: required_string(object, "prefix")?,
        suffix: Some(defaulted_string(object, "suffix")?),
        complete: Some(defaulted_bool(object, "complete", false)?),
        include_runtime_context: Some(defaulted_bool(object, "includeRuntimeContext", true)?),
        extra,
    })
}

pub struct Section<'a> {
    pub name: &'static str,
    pub order_key: &'static str,
    /// Current numeric value of `order_key` in the canonical system-prompt table.
    pub order: i64,
    pub text: &'a str,
    pub complete: bool,
    /// Persona templates use the registry's strict prompt-variable interpolation.
    pub interpolate: bool,
}

/// Prompt registry adapter for scope-owned registrations and strict rendering.
///
/// Implementations must use the supplied numeric `order` (the value the
/// system-prompt order table assigns to `order_key`), copy `text` into the
/// retained registration, and attach every registration to `ctx` with a Cordis effect.
/// That ownership is what makes unloading this row reveal the previous scoped
/// or deployment persona definition.
pub trait PromptRegistry: Send + Sync {
    fn section(&self, ctx: &Context, section: Section<'_>) -> Result<()>;
    fn suppress_runtime_context(&self, ctx: &Context) -> Result<()>;
}

#[derive(Clone)]
pub struct PromptService(pub Arc<dyn PromptRegistry>);

pub struct Persona(pub Config);

/// Register persona prefix and suffix overrides in the mounting context.
///
/// This is the Rust counterpart of the TypeScript function-plugin `apply`
/// export: registration order, section names, order-table keys, complete mode,
/// empty-suffix shadowing, and runtime-context suppression are part of the
/// externally visible behavior.
pub fn apply(ctx: &Context, config: &Config) -> Result<()> {
    let registry = ctx
        .get::<PromptService>(SERVICE)
        .ok_or_else(|| anyhow!("systemPrompt service is unavailable"))?;
    registry.0.section(
        ctx,
        Section {
            name: PERSONA_PREFIX_SECTION,
            order_key: "DEPLOYMENT_PERSONA_PREFIX",
            order: PERSONA_PREFIX_ORDER,
            text: &config.prefix,
            complete: config.complete.unwrap_or(false),
            interpolate: true,
        },
    )?;
    registry.0.section(
        ctx,
        Section {
            name: PERSONA_SUFFIX_SECTION,
            order_key: "DEPLOYMENT_PERSONA_SUFFIX",
            order: PERSONA_SUFFIX_ORDER,
            text: config.suffix.as_deref().unwrap_or(""),
            complete: false,
            interpolate: true,
        },
    )?;
    if !config.include_runtime_context.unwrap_or(true) {
        registry.0.suppress_runtime_context(ctx)?;
    }
    Ok(())
}

#[async_trait]
impl Plugin for Persona {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        apply(ctx, &self.0)
    }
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
    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(Persona(validate_config(&config)?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_cordis::Runtime;
    use dsh_prelude::{
        futures::executor::block_on,
        serde_json::{Value, json},
    };
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    #[derive(Debug, PartialEq, Eq)]
    struct RecordedSection {
        name: &'static str,
        order_key: &'static str,
        order: i64,
        text: String,
        complete: bool,
        interpolate: bool,
    }

    #[derive(Default)]
    struct SpyState {
        sections: Mutex<Vec<RecordedSection>>,
        suppressions: AtomicUsize,
        disposed: AtomicUsize,
    }

    #[derive(Clone, Default)]
    struct Spy {
        state: Arc<SpyState>,
    }

    impl PromptRegistry for Spy {
        fn section(&self, ctx: &Context, section: Section<'_>) -> Result<()> {
            self.state.sections.lock().unwrap().push(RecordedSection {
                name: section.name,
                order_key: section.order_key,
                order: section.order,
                text: section.text.to_owned(),
                complete: section.complete,
                interpolate: section.interpolate,
            });
            let state = self.state.clone();
            ctx.effect(move || async move {
                state.disposed.fetch_add(1, Ordering::SeqCst);
            })?;
            Ok(())
        }

        fn suppress_runtime_context(&self, ctx: &Context) -> Result<()> {
            self.state.suppressions.fetch_add(1, Ordering::SeqCst);
            let state = self.state.clone();
            ctx.effect(move || async move {
                state.disposed.fetch_add(1, Ordering::SeqCst);
            })?;
            Ok(())
        }
    }

    struct Provider(Spy);

    #[async_trait]
    impl Plugin for Provider {
        fn name(&self) -> &'static str {
            "system-prompt-provider"
        }

        async fn apply(&self, ctx: &Context) -> Result<()> {
            ctx.provide(SERVICE, Arc::new(PromptService(Arc::new(self.0.clone()))))?;
            Ok(())
        }
    }

    struct Row(Config);

    #[async_trait]
    impl Plugin for Row {
        fn name(&self) -> &'static str {
            "row"
        }

        async fn apply(&self, ctx: &Context) -> Result<()> {
            apply(ctx, &self.0)
        }
    }

    #[test]
    fn config_defaults_match_schema_normalization() {
        let config = validate_config(&json!({ "prefix": "Persona." })).unwrap();
        assert_eq!(config.prefix, "Persona.");
        assert_eq!(config.suffix.as_deref(), Some(""));
        assert_eq!(config.complete, Some(false));
        assert_eq!(config.include_runtime_context, Some(true));

        let nulls = validate_config(&json!({
            "prefix": "Persona.",
            "suffix": null,
            "complete": null,
            "includeRuntimeContext": null,
            "unrecognized": "accepted like the non-strict object resolver",
        }))
        .unwrap();
        assert_eq!(nulls.suffix.as_deref(), Some(""));
        assert_eq!(nulls.complete, Some(false));
        assert_eq!(nulls.include_runtime_context, Some(true));
        assert_eq!(
            nulls.extra.get("unrecognized"),
            Some(&Value::String(
                "accepted like the non-strict object resolver".to_owned()
            ))
        );

        let serde_config: Config = serde_json::from_value(json!({ "prefix": "Persona." })).unwrap();
        assert_eq!(serde_config.suffix, None);
        assert_eq!(serde_config.complete, None);
        assert_eq!(serde_config.include_runtime_context, None);
    }

    #[test]
    fn config_validation_uses_cordis_schemastery_messages() {
        assert_eq!(
            validate_config(&json!({})).unwrap_err().to_string(),
            "invalid config:\n  - missing required value (at prefix)"
        );
        assert_eq!(
            validate_config(&json!({ "prefix": null }))
                .unwrap_err()
                .to_string(),
            "invalid config:\n  - missing required value (at prefix)"
        );
        assert_eq!(
            validate_config(&json!({ "prefix": 7 }))
                .unwrap_err()
                .to_string(),
            "invalid config:\n  - expected string but got 7 (at prefix)"
        );
        assert_eq!(
            validate_config(&json!({ "prefix": "x", "complete": "yes" }))
                .unwrap_err()
                .to_string(),
            "invalid config:\n  - expected boolean but got yes (at complete)"
        );
        assert_eq!(
            validate_config(&json!(false)).unwrap_err().to_string(),
            "invalid config:\n  - expected object but got false"
        );
    }

    #[test]
    fn apply_registers_prefix_suffix_and_suppression_in_order() {
        block_on(async {
            let spy = Spy::default();
            let mut runtime = Runtime::new();
            runtime.mount(&Provider(spy.clone())).await.unwrap();
            runtime
                .mount(&Row(Config {
                    prefix: "Only this.".to_owned(),
                    suffix: Some("Workspace {{cwd}}.".to_owned()),
                    complete: Some(true),
                    include_runtime_context: Some(false),
                    extra: serde_json::Map::new(),
                }))
                .await
                .unwrap();

            assert_eq!(
                *spy.state.sections.lock().unwrap(),
                [
                    RecordedSection {
                        name: PERSONA_PREFIX_SECTION,
                        order_key: "DEPLOYMENT_PERSONA_PREFIX",
                        order: PERSONA_PREFIX_ORDER,
                        text: "Only this.".to_owned(),
                        complete: true,
                        interpolate: true,
                    },
                    RecordedSection {
                        name: PERSONA_SUFFIX_SECTION,
                        order_key: "DEPLOYMENT_PERSONA_SUFFIX",
                        order: PERSONA_SUFFIX_ORDER,
                        text: "Workspace {{cwd}}.".to_owned(),
                        complete: false,
                        interpolate: true,
                    },
                ]
            );
            assert_eq!(spy.state.suppressions.load(Ordering::SeqCst), 1);

            runtime.shutdown().await;
            assert_eq!(spy.state.disposed.load(Ordering::SeqCst), 3);
        });
    }

    #[test]
    fn apply_keeps_runtime_context_by_default() {
        block_on(async {
            let spy = Spy::default();
            let mut runtime = Runtime::new();
            runtime.mount(&Provider(spy.clone())).await.unwrap();
            runtime
                .mount(&Row(
                    serde_json::from_value(json!({ "prefix": "Scoped." })).unwrap()
                ))
                .await
                .unwrap();
            assert_eq!(spy.state.suppressions.load(Ordering::SeqCst), 0);
            let sections = spy.state.sections.lock().unwrap();
            assert!(!sections[0].complete);
            assert_eq!(sections[1].text, "");
            drop(sections);
            runtime.shutdown().await;
        });
    }

    #[test]
    fn factory_declares_system_prompt_injection() {
        let factory = Factory::default();
        assert_eq!(factory.required_services(), [SERVICE.to_owned()]);
        let plugin = factory.create(json!({ "prefix": "Persona." })).unwrap();
        assert_eq!(plugin.name(), NAME);
    }
}

pub mod contract;

pub use contract::{
    DEPLOYMENT_PERSONA_PREFIX_ORDER, DEPLOYMENT_PERSONA_SUFFIX_ORDER, INJECT, PLUGIN_NAME,
    PersonaConfig, PersonaRegistrations, PromptSectionRegistration, registrations,
};
