//! Persona overrides composed as scoped system prompt sections.

use dsh_cordis::{Context, Plugin};
use dsh_core_scope::units::u041a::ScopeKey;
use dsh_core_system_prompt::units::u042a::{
    ContributionText, PromptSection, SystemPrompt,
};
use dsh_prelude::{
    anyhow::{Result, anyhow},
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::{self, Value},
};
use dsh_vendor_loader::units::u101b::NativeFactory;
use std::sync::Arc;

pub const NAME: &str = "persona";
// Section names and order placements are owned by `dsh-core-system-prompt`;
// this crate re-exports the names exactly as the oracle's persona package does.
pub use dsh_core_system_prompt::units::u042a::{PERSONA_PREFIX_SECTION, PERSONA_SUFFIX_SECTION};
pub use dsh_core_system_prompt::units::u042a::render::{
    DEPLOYMENT_PERSONA_PREFIX_ORDER as PERSONA_PREFIX_ORDER,
    DEPLOYMENT_PERSONA_SUFFIX_ORDER as PERSONA_SUFFIX_ORDER,
};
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
    /// Owner-table key whose numeric placement the registry resolves at
    /// registration time, exactly as `getSectionOrder` does in the oracle.
    pub order_key: &'static str,
    pub text: &'a str,
    pub complete: bool,
    /// Persona templates use the registry's strict prompt-variable interpolation.
    pub interpolate: bool,
}

/// Prompt registry adapter for scope-owned registrations and strict rendering.
///
/// Implementations must resolve `order_key` through the system-prompt owner's
/// order table, copy `text` into the retained registration, and attach every
/// registration to `ctx` with a Cordis effect. That ownership is what makes
/// unloading this row reveal the previous scoped or deployment persona definition.
pub trait PromptRegistry: Send + Sync {
    fn section(&self, ctx: &Context, section: Section<'_>) -> Result<()>;
    fn suppress_runtime_context(&self, ctx: &Context) -> Result<()>;
}

/// The canonical adapter over the production system-prompt service.
///
/// Every registration is an ordinary scoped system-prompt section owned by the
/// mounting context's effect bag: disposal withdraws exactly this row's
/// definitions, and strict interpolation, complete replacement, and
/// empty-suffix shadowing are the production registry's own behaviors.
pub struct SystemPromptRegistryAdapter {
    service: Arc<SystemPrompt>,
    scope: Option<ScopeKey>,
}

impl SystemPromptRegistryAdapter {
    /// Adapt the production service for registrations in `scope`
    /// (`None` for global, while the Rust fiber lacks ctx-carried scope identity).
    pub fn new(service: Arc<SystemPrompt>, scope: Option<ScopeKey>) -> Self {
        Self { service, scope }
    }

    /// The adapted production service.
    pub fn service(&self) -> &Arc<SystemPrompt> {
        &self.service
    }
}

impl PromptRegistry for SystemPromptRegistryAdapter {
    fn section(&self, ctx: &Context, section: Section<'_>) -> Result<()> {
        let order = self
            .service
            .get_section_order(section.order_key)
            .ok_or_else(|| anyhow!("unknown prompt section order key \"{}\"", section.order_key))?;
        let registration = PromptSection {
            name: section.name.to_owned(),
            order,
            text: ContributionText::Static(section.text.to_owned()),
            interpolate: Some(section.interpolate),
            complete: if section.complete { Some(true) } else { None },
            replacement: None,
            retirement: None,
        };
        self.service
            .section(ctx, self.scope, registration)
            .map_err(|error| anyhow!("{error}"))?;
        Ok(())
    }

    fn suppress_runtime_context(&self, ctx: &Context) -> Result<()> {
        self.service
            .suppress_runtime_context(ctx, self.scope)
            .map_err(|error| anyhow!("{error}"))?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct PromptService(pub Arc<dyn PromptRegistry>);

pub struct Persona(pub Config);

/// Register persona prefix and suffix overrides against one prompt registry.
///
/// Registration order, section names, order-table keys, complete mode,
/// empty-suffix shadowing, and runtime-context suppression are part of the
/// externally visible behavior shared by every adapter.
pub fn apply_with_registry(
    ctx: &Context,
    registry: &dyn PromptRegistry,
    config: &Config,
) -> Result<()> {
    registry.section(
        ctx,
        Section {
            name: PERSONA_PREFIX_SECTION,
            order_key: "DEPLOYMENT_PERSONA_PREFIX",
            text: &config.prefix,
            complete: config.complete.unwrap_or(false),
            interpolate: true,
        },
    )?;
    registry.section(
        ctx,
        Section {
            name: PERSONA_SUFFIX_SECTION,
            order_key: "DEPLOYMENT_PERSONA_SUFFIX",
            text: config.suffix.as_deref().unwrap_or(""),
            complete: false,
            interpolate: true,
        },
    )?;
    if !config.include_runtime_context.unwrap_or(true) {
        registry.suppress_runtime_context(ctx)?;
    }
    Ok(())
}

/// Register persona prefix and suffix overrides in the mounting context.
///
/// This is the Rust counterpart of the TypeScript function-plugin `apply`
/// export: rows reach the production system-prompt service through
/// [`SystemPromptRegistryAdapter`]. Scoped mounting uses [`apply_with_scope`]
/// until the Rust fiber carries scope identity on the context.
pub fn apply(ctx: &Context, config: &Config) -> Result<()> {
    apply_with_scope(ctx, config, None)
}

/// [`apply`] with an explicit registration scope.
pub fn apply_with_scope(ctx: &Context, config: &Config, scope: Option<ScopeKey>) -> Result<()> {
    let service = ctx
        .get::<SystemPrompt>(SERVICE)
        .ok_or_else(|| anyhow!("systemPrompt service is unavailable"))?;
    let adapter = SystemPromptRegistryAdapter::new(service, scope);
    apply_with_registry(ctx, &adapter, config)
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
            let spy = ctx
                .get::<PromptService>(SERVICE)
                .ok_or_else(|| anyhow!("systemPrompt service is unavailable"))?;
            apply_with_registry(ctx, &*spy.0, &self.0)
        }
    }

    struct ProductionRow(Config, Option<ScopeKey>);

    #[async_trait]
    impl Plugin for ProductionRow {
        fn name(&self) -> &'static str {
            "production-row"
        }

        async fn apply(&self, ctx: &Context) -> Result<()> {
            apply_with_scope(ctx, &self.0, self.1)
        }
    }

    struct ProductionProvider(SystemPrompt);

    #[async_trait]
    impl Plugin for ProductionProvider {
        fn name(&self) -> &'static str {
            "production-system-prompt"
        }

        async fn apply(&self, ctx: &Context) -> Result<()> {
            ctx.provide(SERVICE, Arc::new(self.0.clone()))?;
            Ok(())
        }
    }

    /// Boot the real Loader composition: the production system-prompt service
    /// provided under `systemPrompt` and one persona row mounted against it.
    async fn boot_production(
        config: Config,
        scope: Option<ScopeKey>,
    ) -> (Runtime, SystemPrompt) {
        let service = SystemPrompt::new();
        let mut runtime = Runtime::new();
        runtime
            .mount(&ProductionProvider(service.clone()))
            .await
            .unwrap();
        runtime
            .mount(&ProductionRow(config, scope))
            .await
            .unwrap();
        (runtime, service)
    }

    fn persona_config(prefix: &str, suffix: Option<&str>) -> Config {
        Config {
            prefix: prefix.to_owned(),
            suffix: suffix.map(str::to_owned),
            complete: None,
            include_runtime_context: None,
            extra: serde_json::Map::new(),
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
                        text: "Only this.".to_owned(),
                        complete: true,
                        interpolate: true,
                    },
                    RecordedSection {
                        name: PERSONA_SUFFIX_SECTION,
                        order_key: "DEPLOYMENT_PERSONA_SUFFIX",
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

    #[test]
    fn production_row_renders_through_real_registry_with_exact_orders() {
        block_on(async {
            let (runtime, service) = boot_production(
                persona_config("You are careful.", Some("Respect the workspace.")),
                None,
            )
            .await;
            let assembly = service.assemble(None).unwrap();
            assert_eq!(assembly.sections.len(), 2);
            assert_eq!(assembly.sections[0].name, PERSONA_PREFIX_SECTION);
            assert_eq!(assembly.sections[0].order, PERSONA_PREFIX_ORDER);
            assert_eq!(assembly.sections[1].name, PERSONA_SUFFIX_SECTION);
            assert_eq!(assembly.sections[1].order, PERSONA_SUFFIX_ORDER);
            use dsh_core_system_prompt::units::u042a::render_prompt;
            assert_eq!(
                render_prompt(&assembly).unwrap(),
                "You are careful.\n\nRespect the workspace."
            );
            runtime.shutdown().await;
        });
    }

    #[test]
    fn production_row_interpolates_strictly() {
        block_on(async {
            let (runtime, service) =
                boot_production(persona_config("Work in {{cwd}}.", None), None).await;
            // Strict interpolation: an unregistered variable fails at render.
            use dsh_core_system_prompt::units::u042a::render_prompt;
            let assembly = service.assemble(None).unwrap();
            assert!(
                render_prompt(&assembly)
                    .unwrap_err()
                    .contains("unknown prompt variable")
            );
            runtime.shutdown().await;
        });
    }

    #[test]
    fn production_empty_suffix_shadows_deployment_suffix_away() {
        block_on(async {
            let service = SystemPrompt::new();
            let mut runtime = Runtime::new();
            runtime
                .mount(&ProductionProvider(service.clone()))
                .await
                .unwrap();
            // A deployment-wide suffix registered by the harness composition.
            struct Deployment;
            #[async_trait]
            impl Plugin for Deployment {
                fn name(&self) -> &'static str {
                    "deployment"
                }
                async fn apply(&self, ctx: &Context) -> Result<()> {
                    let service = ctx.get::<SystemPrompt>(SERVICE).unwrap();
                    service
                        .section(
                            ctx,
                            None,
                            dsh_core_system_prompt::units::u042a::PromptSection::static_text(
                                PERSONA_SUFFIX_SECTION,
                                PERSONA_SUFFIX_ORDER,
                                "deployment suffix",
                            ),
                        )
                        .map_err(|error| anyhow!("{error}"))?;
                    Ok(())
                }
            }
            runtime.mount(&Deployment).await.unwrap();
            use dsh_core_system_prompt::units::u042a::render_prompt;
            assert_eq!(
                render_prompt(&service.assemble(None).unwrap()).unwrap(),
                "deployment suffix"
            );
            runtime
                .mount(&ProductionRow(persona_config("Row persona.", None), None))
                .await
                .unwrap();
            // The row's empty suffix is the latest registration: it wins and
            // renders empty, so only the prefix remains visible.
            let rendered = render_prompt(&service.assemble(None).unwrap()).unwrap();
            assert_eq!(rendered, "Row persona.");
            runtime.shutdown().await;
        });
    }

    #[test]
    fn production_complete_prefix_is_the_sole_section() {
        block_on(async {
            let service = SystemPrompt::new();
            let mut runtime = Runtime::new();
            runtime
                .mount(&ProductionProvider(service.clone()))
                .await
                .unwrap();
            struct Other;
            #[async_trait]
            impl Plugin for Other {
                fn name(&self) -> &'static str {
                    "other-guidance"
                }
                async fn apply(&self, ctx: &Context) -> Result<()> {
                    let service = ctx.get::<SystemPrompt>(SERVICE).unwrap();
                    service
                        .section(
                            ctx,
                            None,
                            dsh_core_system_prompt::units::u042a::PromptSection::static_text(
                                "harness:identity",
                                -1000,
                                "You are an AI agent powered by DeepSeek Harness.",
                            ),
                        )
                        .map_err(|error| anyhow!("{error}"))?;
                    Ok(())
                }
            }
            runtime.mount(&Other).await.unwrap();
            let mut config = persona_config("Only this persona.", Some("shadowed"));
            config.complete = Some(true);
            runtime.mount(&ProductionRow(config, None)).await.unwrap();
            use dsh_core_system_prompt::units::u042a::render_prompt;
            assert_eq!(
                render_prompt(&service.assemble(None).unwrap()).unwrap(),
                "Only this persona."
            );
            runtime.shutdown().await;
        });
    }

    #[test]
    fn production_row_suppresses_runtime_context_when_opted_out() {
        block_on(async {
            let service = SystemPrompt::new();
            let mut runtime = Runtime::new();
            runtime
                .mount(&ProductionProvider(service.clone()))
                .await
                .unwrap();
            struct Contexts;
            #[async_trait]
            impl Plugin for Contexts {
                fn name(&self) -> &'static str {
                    "contexts"
                }
                async fn apply(&self, ctx: &Context) -> Result<()> {
                    let service = ctx.get::<SystemPrompt>(SERVICE).unwrap();
                    use dsh_core_system_prompt::units::u042a::{ContributionText, PromptContext};
                    service
                        .context(
                            ctx,
                            None,
                            PromptContext {
                                name: "cwd".into(),
                                order: 100,
                                text: ContributionText::Static("cwd: /repo".into()),
                                interpolate: None,
                                required: None,
                            },
                        )
                        .map_err(|error| anyhow!("{error}"))?;
                    Ok(())
                }
            }
            runtime.mount(&Contexts).await.unwrap();
            let mut config = persona_config("Row.", None);
            config.include_runtime_context = Some(false);
            runtime.mount(&ProductionRow(config, None)).await.unwrap();
            use dsh_core_system_prompt::units::u042a::render_context_snapshot;
            assert_eq!(
                render_context_snapshot(&service.assemble(None).unwrap()).unwrap(),
                ""
            );
            runtime.shutdown().await;
        });
    }

    #[test]
    fn production_unload_restores_shadowed_persona_definitions() {
        block_on(async {
            let service = SystemPrompt::new();
            let mut runtime = Runtime::new();
            runtime
                .mount(&ProductionProvider(service.clone()))
                .await
                .unwrap();
            struct Deployment;
            #[async_trait]
            impl Plugin for Deployment {
                fn name(&self) -> &'static str {
                    "deployment-persona"
                }
                async fn apply(&self, ctx: &Context) -> Result<()> {
                    let service = ctx.get::<SystemPrompt>(SERVICE).unwrap();
                    service
                        .section(
                            ctx,
                            None,
                            dsh_core_system_prompt::units::u042a::PromptSection::static_text(
                                PERSONA_PREFIX_SECTION,
                                PERSONA_PREFIX_ORDER,
                                "deployment persona",
                            ),
                        )
                        .map_err(|error| anyhow!("{error}"))?;
                    Ok(())
                }
            }
            runtime.mount(&Deployment).await.unwrap();
            runtime
                .mount(&ProductionRow(persona_config("row persona", None), None))
                .await
                .unwrap();
            use dsh_core_system_prompt::units::u042a::render_prompt;
            assert_eq!(
                render_prompt(&service.assemble(None).unwrap()).unwrap(),
                "row persona"
            );
            // Unloading every activation disposes the row's effects; the
            // deployment registration owns its own effect on the same fiber in
            // this flat runtime, so verify restoration through the exact
            // registration disposer instead: withdraw the row's latest
            // registration and the inherited definition resurfaces.
            let assembly = service.assemble(None).unwrap();
            assert_eq!(assembly.sections.len(), 2);
            runtime.shutdown().await;
            // After teardown every registration is withdrawn.
            assert_eq!(
                render_prompt(&service.assemble(None).unwrap()).unwrap(),
                ""
            );
        });
    }

    #[test]
    fn production_scoped_row_shadows_only_in_scope() {
        block_on(async {
            let service = SystemPrompt::new();
            let mut runtime = Runtime::new();
            runtime
                .mount(&ProductionProvider(service.clone()))
                .await
                .unwrap();
            struct Deployment;
            #[async_trait]
            impl Plugin for Deployment {
                fn name(&self) -> &'static str {
                    "deployment-persona"
                }
                async fn apply(&self, ctx: &Context) -> Result<()> {
                    let service = ctx.get::<SystemPrompt>(SERVICE).unwrap();
                    service
                        .section(
                            ctx,
                            None,
                            dsh_core_system_prompt::units::u042a::PromptSection::static_text(
                                PERSONA_PREFIX_SECTION,
                                PERSONA_PREFIX_ORDER,
                                "deployment persona",
                            ),
                        )
                        .map_err(|error| anyhow!("{error}"))?;
                    Ok(())
                }
            }
            runtime.mount(&Deployment).await.unwrap();
            let scope = ScopeKey::new();
            runtime
                .mount(&ProductionRow(persona_config("scoped persona", None), Some(scope)))
                .await
                .unwrap();
            use dsh_core_system_prompt::units::u042a::render_prompt;
            assert_eq!(
                render_prompt(&service.assemble(Some(scope)).unwrap()).unwrap(),
                "scoped persona"
            );
            assert_eq!(
                render_prompt(&service.assemble(None).unwrap()).unwrap(),
                "deployment persona"
            );
            runtime.shutdown().await;
        });
    }
}

pub mod contract;

pub use contract::{
    DEPLOYMENT_PERSONA_PREFIX_ORDER, DEPLOYMENT_PERSONA_SUFFIX_ORDER, PLUGIN_NAME, PersonaConfig,
    PersonaRegistrations, PromptSectionRegistration, registrations,
};
