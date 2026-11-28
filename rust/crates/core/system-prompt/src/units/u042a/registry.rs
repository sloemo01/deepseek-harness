//! Production system-prompt registry service: scoped, effect-owned section,
//! context, variable, and runtime-context-suppression registration.
//!
//! Ported from the service half of `packages/core/system-prompt/src/index.ts`.
//! Registrations attach to the mounting [`Context`] as Cordis effects, so
//! unloading a contributor withdraws exactly its own entries and reveals any
//! shadowed definitions — the unload-restoration behavior persona rows and
//! guidance plugins rely on.
//!
//! Migration boundary (documented contract decisions):
//! - Scope keys are explicit parameters because the Rust Cordis fiber does not
//!   yet carry scope identity; callers pass the same [`ScopeKey`] they use for
//!   other scoped services. The parent chain resolves through the service's
//!   owned [`ScopeGraph`], which is shared by cloning.
//! - The assembly waterfall, Session admission writes, and tool-schema
//!   providers are owned by their integration lanes; this service covers the
//!   registry composition every prompt contributor needs, and `assemble`
//!   produces the registry-only presentation exactly as the oracle does when
//!   no session is supplied.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, MutexGuard};

use dsh_cordis::Context;
use dsh_core_scope::units::u041a::{
    AnonymousEntries, NamedEntries, ScopeGraph, ScopeKey, ScopedLayers,
};

use super::render::{AssembledContext, AssembledSection, PromptAssembly};
use super::{SystemPromptError, sort_sections_keyed};

/// Per-assembly inputs visible to dynamic providers.
///
/// Merge-extensible in TypeScript; the Rust port carries the scope and leaves
/// plugin-defined fields to the integration lane that owns the waterfall.
#[derive(Debug, Clone, Copy, Default)]
pub struct AssembleContext {
    /// Scope whose providers participate; `None` assembles global providers only.
    pub scope: Option<ScopeKey>,
}

/// Static or provider-evaluated contribution text.
#[derive(Clone)]
pub enum ContributionText {
    /// Fixed text copied into the registration.
    Static(String),
    /// Evaluated with each assembly's context only while effective.
    ///
    /// Providers are fallible exactly as in the oracle: a throwing provider
    /// fails the assembly (`Agent prompt assembly fails while the projection
    /// reader is not ready` is one oracle consumer of this behavior).
    Dynamic(Arc<dyn Fn(&AssembleContext) -> Result<String, String> + Send + Sync>),
}

impl ContributionText {
    pub fn resolve(&self, context: &AssembleContext) -> Result<String, String> {
        match self {
            Self::Static(text) => Ok(text.clone()),
            Self::Dynamic(provider) => provider(context),
        }
    }
}

impl std::fmt::Debug for ContributionText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Static(text) => f.debug_tuple("Static").field(text).finish(),
            Self::Dynamic(_) => f.write_str("Dynamic(..)"),
        }
    }
}

/// One contributed section of the system prompt (registry input).
#[derive(Clone, Debug)]
pub struct PromptSection {
    /// Logical source name; the nearest scope and latest registration in that scope win.
    pub name: String,
    /// Ascending concatenation order; equal orders use code-unit name order.
    pub order: i64,
    /// Static text or provider evaluated with that assembly's context.
    pub text: ContributionText,
    /// Whether to interpolate prompt variables. Defaults to true.
    pub interpolate: Option<bool>,
    /// Treat this contribution as the complete system prompt.
    pub complete: Option<bool>,
    /// Optional trimmed notice before changed text; blank text suppresses the notice.
    pub replacement: Option<String>,
    /// Literal nonempty notice admitted when no visible registration remains.
    pub retirement: Option<String>,
}

impl PromptSection {
    /// One static-text section with defaulted optional fields.
    pub fn static_text(name: impl Into<String>, order: i64, text: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            order,
            text: ContributionText::Static(text.into()),
            interpolate: None,
            complete: None,
            replacement: None,
            retirement: None,
        }
    }
}

/// Dynamic model context materialized as a durable user-role snapshot.
#[derive(Clone)]
pub struct PromptContext {
    /// Unique name — duplicate registration in one layer fails.
    pub name: String,
    /// Contexts are joined in ascending order.
    pub order: i64,
    /// Static text or provider evaluated at assembly and admission refresh.
    pub text: ContributionText,
    /// Whether to interpolate prompt variables. Defaults to true.
    pub interpolate: Option<bool>,
    /// Keep this operational context when optional runtime context is disabled.
    pub required: Option<bool>,
}

impl std::fmt::Debug for PromptContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PromptContext")
            .field("name", &self.name)
            .field("order", &self.order)
            .finish_non_exhaustive()
    }
}

/// Prompt-variable provider evaluated for each assembly.
pub type VariableProvider = Arc<dyn Fn(&AssembleContext) -> Option<String> + Send + Sync>;

/// Live registration shared with the assembly logic.
///
/// `disposed_at` is zero while live; disposal stamps the service-local order.
/// Retirement notices are stamped but session-side admission of retirement is
/// owned by the session-integration lane.
#[derive(Debug)]
pub struct SectionRegistration {
    definition: PromptSection,
    disposed_at: AtomicU64,
}

impl SectionRegistration {
    /// The registered definition.
    pub fn definition(&self) -> &PromptSection {
        &self.definition
    }

    /// Whether this registration has been disposed.
    pub fn is_disposed(&self) -> bool {
        self.disposed_at.load(AtomicOrdering::SeqCst) != 0
    }
}

/// All prompt registrations owned by one global or scoped layer.
struct PromptLayer {
    /// Same-name registrations in insertion order; disposal removes the exact entry.
    sections: HashMap<String, Vec<Arc<SectionRegistration>>>,
    contexts: NamedEntries<PromptContext>,
    runtime_context_suppressors: AnonymousEntries<()>,
    variables: NamedEntries<VariableProvider>,
}

impl PromptLayer {
    fn new() -> Self {
        Self {
            sections: HashMap::new(),
            contexts: NamedEntries::new(),
            runtime_context_suppressors: AnonymousEntries::new(),
            variables: NamedEntries::new(),
        }
    }
}

impl dsh_core_scope::units::u041a::ScopeLayer for PromptLayer {
    fn is_empty(&self) -> bool {
        self.sections.is_empty()
            && self.contexts.is_empty()
            && self.runtime_context_suppressors.is_empty()
            && self.variables.is_empty()
    }
}

struct SystemPromptInner {
    layers: ScopedLayers<PromptLayer>,
    retirement_clock: u64,
}

impl SystemPromptInner {
    fn lock<'a>(state: &'a Arc<Mutex<Self>>) -> MutexGuard<'a, Self> {
        state.lock().expect("system prompt registry poisoned")
    }
}

/// Exact registration disposer. Idempotent: disposal through the Cordis effect
/// at unload and through this handle share one outcome, matching the once-only
/// Cordis effect disposer the oracle returns.
#[derive(Clone)]
pub struct RegistrationDisposer {
    state: Arc<Mutex<SystemPromptInner>>,
    registration: Arc<SectionRegistration>,
    scope: Option<ScopeKey>,
}

impl RegistrationDisposer {
    /// Withdraw the registration, revealing shadowed definitions.
    ///
    /// Returns whether this call performed the disposal (false when already disposed).
    pub fn dispose(&self) -> bool {
        dispose_section_registration(&self.state, &self.registration, self.scope)
    }
}

fn dispose_section_registration(
    state: &Arc<Mutex<SystemPromptInner>>,
    registration: &Arc<SectionRegistration>,
    scope: Option<ScopeKey>,
) -> bool {
    let mut inner = SystemPromptInner::lock(state);
    // 0 means live; orders start at 1 so the stamp doubles as the liveness flag.
    if registration
        .disposed_at
        .compare_exchange(
            0,
            inner.retirement_clock,
            AtomicOrdering::SeqCst,
            AtomicOrdering::SeqCst,
        )
        .is_err()
    {
        return false;
    }
    inner.retirement_clock += 1;
    let layer = inner.layers.layer_mut(scope);
    let name = registration.definition.name.clone();
    let mut remove_key = false;
    if let Some(registrations) = layer.sections.get_mut(&name) {
        registrations.retain(|entry| !Arc::ptr_eq(entry, registration));
        remove_key = registrations.is_empty();
    }
    if remove_key {
        layer.sections.remove(&name);
    }
    inner.layers.prune_if_empty(scope);
    true
}

fn valid_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Registry service for the prompt inputs assembled before each model step.
///
/// Cheap to clone: every clone shares one registration state, so the service
/// handle published under `systemPrompt` and the copies held by adapters
/// observe identical registrations.
#[derive(Clone)]
pub struct SystemPrompt {
    state: Arc<Mutex<SystemPromptInner>>,
    graph: ScopeGraph,
}

impl Default for SystemPrompt {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemPrompt {
    /// An empty registry with its own scope graph.
    pub fn new() -> Self {
        let graph = ScopeGraph::new();
        Self {
            state: Arc::new(Mutex::new(SystemPromptInner {
                layers: ScopedLayers::new(graph.clone(), |_| PromptLayer::new()),
                // 0 is reserved as the live flag; disposal orders start at 1.
                retirement_clock: 1,
            })),
            graph,
        }
    }

    /// The shared scope graph, for agents binding their scope's parent chain.
    pub fn scope_graph(&self) -> ScopeGraph {
        self.graph.clone()
    }

    /// Resolve the centrally owned placement of a repository prompt section.
    ///
    /// Returns `None` for names outside the owner table — the exact analogue
    /// of the oracle's compile-time `keyof typeof SECTION_ORDERS` rejection.
    pub fn get_section_order(&self, name: &str) -> Option<i64> {
        super::render::section_order(name)
    }

    /// Resolve the centrally owned placement of a repository runtime context.
    pub fn get_context_order(&self, name: &str) -> Option<i64> {
        super::render::context_order(name)
    }

    /// Register a section; the nearest scope wins, then the latest registration
    /// within that scope. Disposal reveals the next live definition.
    ///
    /// Attaches the exact disposal to `ctx` as a Cordis effect and returns a
    /// handle sharing the same once-only outcome.
    pub fn section(
        &self,
        ctx: &Context,
        scope: Option<ScopeKey>,
        section: PromptSection,
    ) -> Result<RegistrationDisposer, SystemPromptError> {
        if let Some(retirement) = &section.retirement
            && retirement.trim().is_empty()
        {
            return Err(SystemPromptError::BlankRetirement(section.name.clone()));
        }
        let registration = Arc::new(SectionRegistration {
            definition: section,
            disposed_at: AtomicU64::new(0),
        });
        {
            let mut inner = SystemPromptInner::lock(&self.state);
            let layer = inner.layers.layer_mut(scope);
            layer
                .sections
                .entry(registration.definition.name.clone())
                .or_default()
                .push(registration.clone());
        }
        let disposer = RegistrationDisposer {
            state: self.state.clone(),
            registration,
            scope,
        };
        let effect = disposer.clone();
        ctx.effect(move || async move {
            effect.dispose();
        })
        .map_err(|error| SystemPromptError::EffectRegistration(error.to_string()))?;
        Ok(disposer)
    }

    /// Register ordered dynamic context in the given scope. Scoped entries
    /// shadow global entries with the same name; duplicates in one layer fail.
    pub fn context(
        &self,
        ctx: &Context,
        scope: Option<ScopeKey>,
        context: PromptContext,
    ) -> Result<(), SystemPromptError> {
        let name = context.name.clone();
        {
            let mut inner = SystemPromptInner::lock(&self.state);
            let layer = inner.layers.layer_mut(scope);
            if layer.contexts.has(&name) {
                return Err(SystemPromptError::DuplicateContextInScope {
                    name,
                    scoped: scope.is_some(),
                });
            }
            layer
                .contexts
                .insert(name.clone(), context)
                .map_err(|_| SystemPromptError::DuplicateContext(name.clone()))?;
        }
        let state = self.state.clone();
        ctx.effect(move || async move {
            let mut inner = SystemPromptInner::lock(&state);
            inner.layers.layer_mut(scope).contexts.remove(&name);
            inner.layers.prune_if_empty(scope);
        })
        .map_err(|error| SystemPromptError::EffectRegistration(error.to_string()))?;
        Ok(())
    }

    /// Suppress optional dynamic runtime-context contributions in the given
    /// scope. Multiple suppressors remain independently disposable.
    pub fn suppress_runtime_context(
        &self,
        ctx: &Context,
        scope: Option<ScopeKey>,
    ) -> Result<(), SystemPromptError> {
        let id = {
            let mut inner = SystemPromptInner::lock(&self.state);
            inner
                .layers
                .layer_mut(scope)
                .runtime_context_suppressors
                .append(())
        };
        let state = self.state.clone();
        ctx.effect(move || async move {
            let mut inner = SystemPromptInner::lock(&state);
            inner
                .layers
                .layer_mut(scope)
                .runtime_context_suppressors
                .remove(id);
            inner.layers.prune_if_empty(scope);
        })
        .map_err(|error| SystemPromptError::EffectRegistration(error.to_string()))?;
        Ok(())
    }

    /// Register a prompt variable in the given scope. Scoped values shadow
    /// globals; invalid or duplicate names fail.
    pub fn variable(
        &self,
        ctx: &Context,
        scope: Option<ScopeKey>,
        name: &str,
        provider: VariableProvider,
    ) -> Result<(), SystemPromptError> {
        if !valid_variable_name(name) {
            return Err(SystemPromptError::InvalidVariableName(name.to_owned()));
        }
        {
            let mut inner = SystemPromptInner::lock(&self.state);
            let layer = inner.layers.layer_mut(scope);
            if layer.variables.has(name) {
                return Err(SystemPromptError::DuplicateVariableInScope {
                    name: name.to_owned(),
                    scoped: scope.is_some(),
                });
            }
            layer
                .variables
                .insert(name, provider)
                .map_err(|_| SystemPromptError::InvalidVariableName(name.to_owned()))?;
        }
        let state = self.state.clone();
        let name = name.to_owned();
        ctx.effect(move || async move {
            let mut inner = SystemPromptInner::lock(&state);
            inner.layers.layer_mut(scope).variables.remove(&name);
            inner.layers.prune_if_empty(scope);
        })
        .map_err(|error| SystemPromptError::EffectRegistration(error.to_string()))?;
        Ok(())
    }

    /// Assemble the registry-only presentation for one scope: effective
    /// sections in canonical order, runtime-context-filtered dynamic contexts,
    /// and shadow-resolved variables.
    ///
    /// Matches the oracle's sessionless assembly: the complete section is the
    /// sole prompt section when one is effective, more than one effective
    /// complete section fails, and suppression keeps only required contexts.
    /// Providers are evaluated after the registry lock is released so dynamic
    /// text may read other services without re-entering the registry.
    pub fn assemble(&self, scope: Option<ScopeKey>) -> Result<PromptAssembly, SystemPromptError> {
        let context = AssembleContext { scope };
        enum ContextProvider {
            Entry(PromptContext),
        }

        let (section_definitions, context_entries, variable_entries, suppressed) = {
            let inner = SystemPromptInner::lock(&self.state);
            let mut visible: Vec<&PromptLayer> = vec![&inner.layers.global];
            visible.extend(inner.layers.chain_layers(scope));

            // Outer scopes are visited first; later registrations replace the
            // effective definition. Disposed registrations stay withdrawn.
            let mut section_by_name: HashMap<String, PromptSection> = HashMap::new();
            let mut section_insertion: Vec<String> = Vec::new();
            for layer in &visible {
                for (name, registrations) in &layer.sections {
                    if !section_by_name.contains_key(name) {
                        section_insertion.push(name.clone());
                    }
                    for registration in registrations {
                        if !registration.is_disposed() {
                            section_by_name.insert(name.clone(), registration.definition.clone());
                        }
                    }
                }
            }

            let suppressed = visible
                .iter()
                .any(|layer| !layer.runtime_context_suppressors.is_empty());

            let mut context_map: HashMap<String, PromptContext> = HashMap::new();
            let mut context_insertion: Vec<String> = Vec::new();
            for layer in &visible {
                for (name, entry) in layer.contexts.entries() {
                    if !context_map.contains_key(name) {
                        context_insertion.push(name.to_owned());
                    }
                    context_map.insert(name.to_owned(), entry.clone());
                }
            }

            let mut variable_map: HashMap<String, VariableProvider> = HashMap::new();
            for layer in &visible {
                for (name, provider) in layer.variables.entries() {
                    variable_map.insert(name.to_owned(), provider.clone());
                }
            }

            let contexts: Vec<ContextProvider> = context_insertion
                .iter()
                .filter_map(|name| context_map.get(name).cloned())
                .map(ContextProvider::Entry)
                .collect();
            let variables: Vec<(String, VariableProvider)> = variable_map.into_iter().collect();
            (
                section_insertion
                    .iter()
                    .filter_map(|name| section_by_name.get(name).cloned())
                    .collect::<Vec<_>>(),
                contexts,
                variables,
                suppressed,
            )
        };

        let complete_names: Vec<String> = section_definitions
            .iter()
            .filter(|section| section.complete == Some(true))
            .map(|section| section.name.clone())
            .collect();
        if complete_names.len() > 1 {
            return Err(SystemPromptError::MultipleCompleteSections(complete_names));
        }

        let mut sections: Vec<AssembledSection> = section_definitions
            .iter()
            .map(|section| {
                Ok(AssembledSection {
                    name: section.name.clone(),
                    order: section.order,
                    text: section.text.resolve(&context)?,
                    interpolate: section.interpolate,
                    complete: section.complete,
                    replacement: section.replacement.clone(),
                    retire: None,
                })
            })
            .collect::<Result<Vec<AssembledSection>, String>>()
            .map_err(SystemPromptError::ProviderFailed)?;
        sort_sections_keyed(&mut sections);

        if let Some(complete) = sections
            .iter()
            .find(|section| section.complete == Some(true))
            .cloned()
        {
            // A registered complete prompt cannot be altered or supplemented.
            sections = vec![complete];
        }

        let mut contexts: Vec<(i64, AssembledContext, bool)> = context_entries
            .iter()
            .map(|ContextProvider::Entry(entry)| {
                Ok((
                    entry.order,
                    AssembledContext {
                        name: entry.name.clone(),
                        text: entry.text.resolve(&context)?,
                        interpolate: entry.interpolate,
                    },
                    entry.required == Some(true),
                ))
            })
            .collect::<Result<Vec<(i64, AssembledContext, bool)>, String>>()
            .map_err(SystemPromptError::ProviderFailed)?;
        contexts.sort_by_key(|(order, _, _)| *order);
        let contexts: Vec<AssembledContext> = contexts
            .into_iter()
            .filter(|(_, _, required)| !suppressed || *required)
            .map(|(_, context, _)| context)
            .collect();

        let variables: std::collections::BTreeMap<String, Option<String>> = variable_entries
            .iter()
            .map(|(name, provider)| (name.clone(), provider(&context)))
            .collect();

        Ok(PromptAssembly {
            sections,
            contexts,
            variables,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u042a::render::{render_context_snapshot, render_prompt};
    use dsh_cordis::Runtime;
    use dsh_prelude::futures::executor::block_on;

    struct Provider {
        service: SystemPrompt,
    }

    #[dsh_prelude::async_trait]
    impl dsh_cordis::Plugin for Provider {
        fn name(&self) -> &'static str {
            "system-prompt"
        }

        async fn apply(&self, ctx: &Context) -> dsh_prelude::anyhow::Result<()> {
            ctx.provide("systemPrompt", Arc::new(self.service.clone()))?;
            Ok(())
        }
    }

    #[derive(Clone, Default)]
    struct CtxSlot(Arc<Mutex<Option<Context>>>);

    struct Capture(CtxSlot);

    #[dsh_prelude::async_trait]
    impl dsh_cordis::Plugin for Capture {
        fn name(&self) -> &'static str {
            "ctx-capture"
        }

        async fn apply(&self, ctx: &Context) -> dsh_prelude::anyhow::Result<()> {
            *self.0.0.lock().unwrap() = Some(ctx.clone());
            Ok(())
        }
    }

    fn booted() -> (Runtime, SystemPrompt, Context) {
        block_on(async {
            let service = SystemPrompt::new();
            let mut runtime = Runtime::new();
            runtime
                .mount(&Provider {
                    service: service.clone(),
                })
                .await
                .unwrap();
            let slot = CtxSlot::default();
            runtime.mount(&Capture(slot.clone())).await.unwrap();
            let ctx = slot.0.lock().unwrap().clone().unwrap();
            (runtime, service, ctx)
        })
    }

    #[test]
    fn section_registration_orders_and_renders() {
        let (_runtime, service, ctx) = booted();
        service
            .section(&ctx, None, PromptSection::static_text("b", 20, "second"))
            .unwrap();
        service
            .section(&ctx, None, PromptSection::static_text("a", 10, "first"))
            .unwrap();
        let assembly = service.assemble(None).unwrap();
        assert_eq!(render_prompt(&assembly).unwrap(), "first\n\nsecond");
    }

    #[test]
    fn disposal_reveals_shadowed_definition_on_unload() {
        block_on(async {
            let service = SystemPrompt::new();
            let mut runtime = Runtime::new();
            runtime
                .mount(&Provider {
                    service: service.clone(),
                })
                .await
                .unwrap();
            let slot = CtxSlot::default();
            runtime.mount(&Capture(slot.clone())).await.unwrap();
            let ctx = slot.0.lock().unwrap().clone().unwrap();
            service
                .section(&ctx, None, PromptSection::static_text("s", 1, "base"))
                .unwrap();
            let scoped = service
                .section(&ctx, None, PromptSection::static_text("s", 1, "override"))
                .unwrap();
            assert_eq!(
                render_prompt(&service.assemble(None).unwrap()).unwrap(),
                "override"
            );
            assert!(scoped.dispose());
            assert!(!scoped.dispose());
            assert_eq!(
                render_prompt(&service.assemble(None).unwrap()).unwrap(),
                "base"
            );
            runtime.shutdown().await;
        });
    }

    #[test]
    fn scoped_sections_shadow_globals() {
        let (_runtime, service, ctx) = booted();
        let scope = ScopeKey::new();
        service
            .section(&ctx, None, PromptSection::static_text("s", 1, "global"))
            .unwrap();
        service
            .section(
                &ctx,
                Some(scope),
                PromptSection::static_text("s", 1, "scoped"),
            )
            .unwrap();
        assert_eq!(
            render_prompt(&service.assemble(Some(scope)).unwrap()).unwrap(),
            "scoped"
        );
        assert_eq!(
            render_prompt(&service.assemble(None).unwrap()).unwrap(),
            "global"
        );
    }

    #[test]
    fn complete_section_is_sole_and_multiple_complete_fails() {
        let (_runtime, service, ctx) = booted();
        let mut complete = PromptSection::static_text("c", 5, "only this");
        complete.complete = Some(true);
        service.section(&ctx, None, complete).unwrap();
        service
            .section(&ctx, None, PromptSection::static_text("other", 1, "hidden"))
            .unwrap();
        let assembly = service.assemble(None).unwrap();
        assert_eq!(assembly.sections.len(), 1);
        assert_eq!(render_prompt(&assembly).unwrap(), "only this");

        let mut second = PromptSection::static_text("c2", 6, "more");
        second.complete = Some(true);
        service.section(&ctx, None, second).unwrap();
        assert!(matches!(
            service.assemble(None),
            Err(SystemPromptError::MultipleCompleteSections(_))
        ));
    }

    #[test]
    fn variables_interpolate_strictly_and_scopes_shadow() {
        let (_runtime, service, ctx) = booted();
        let scope = ScopeKey::new();
        service
            .variable(&ctx, None, "cwd", Arc::new(|_| Some("/global".into())))
            .unwrap();
        service
            .variable(
                &ctx,
                Some(scope),
                "cwd",
                Arc::new(|_| Some("/scoped".into())),
            )
            .unwrap();
        service
            .section(
                &ctx,
                None,
                PromptSection::static_text("s", 1, "Work in {{cwd}}."),
            )
            .unwrap();
        assert_eq!(
            render_prompt(&service.assemble(Some(scope)).unwrap()).unwrap(),
            "Work in /scoped."
        );
        assert_eq!(
            render_prompt(&service.assemble(None).unwrap()).unwrap(),
            "Work in /global."
        );
        assert!(
            service
                .variable(&ctx, None, "Bad", Arc::new(|_| None))
                .is_err()
        );
    }

    #[test]
    fn suppression_keeps_only_required_contexts() {
        let (_runtime, service, ctx) = booted();
        let optional = PromptContext {
            name: "opt".into(),
            order: 1,
            text: ContributionText::Static("optional".into()),
            interpolate: None,
            required: None,
        };
        let mut required = optional.clone();
        required.name = "req".into();
        required.order = 0;
        required.text = ContributionText::Static("required".into());
        required.required = Some(true);
        service.context(&ctx, None, optional).unwrap();
        service.context(&ctx, None, required).unwrap();
        assert_eq!(
            render_context_snapshot(&service.assemble(None).unwrap()).unwrap(),
            "Current runtime context. This snapshot supersedes earlier runtime-context snapshots.\n\nrequired\n\noptional"
        );
        service.suppress_runtime_context(&ctx, None).unwrap();
        assert_eq!(
            render_context_snapshot(&service.assemble(None).unwrap()).unwrap(),
            "Current runtime context. This snapshot supersedes earlier runtime-context snapshots.\n\nrequired"
        );
    }

    #[test]
    fn blank_retirement_is_rejected() {
        let (_runtime, service, ctx) = booted();
        let mut section = PromptSection::static_text("s", 1, "x");
        section.retirement = Some("   ".into());
        assert!(matches!(
            service.section(&ctx, None, section),
            Err(SystemPromptError::BlankRetirement(_))
        ));
    }

    #[test]
    fn duplicate_context_in_one_layer_fails() {
        let (_runtime, service, ctx) = booted();
        let entry = PromptContext {
            name: "dup".into(),
            order: 1,
            text: ContributionText::Static("x".into()),
            interpolate: None,
            required: None,
        };
        service.context(&ctx, None, entry.clone()).unwrap();
        assert!(service.context(&ctx, None, entry).is_err());
    }

    #[test]
    fn dynamic_text_evaluates_per_assembly() {
        let (_runtime, service, ctx) = booted();
        let counter = Arc::new(AtomicU64::new(0));
        let counting = counter.clone();
        let section = PromptSection {
            name: "dyn".into(),
            order: 1,
            text: ContributionText::Dynamic(Arc::new(move |_| {
                let next = counting.fetch_add(1, AtomicOrdering::SeqCst);
                Ok(format!("render {next}"))
            })),
            interpolate: None,
            complete: None,
            replacement: None,
            retirement: None,
        };
        service.section(&ctx, None, section).unwrap();
        assert_eq!(
            render_prompt(&service.assemble(None).unwrap()).unwrap(),
            "render 0"
        );
        assert_eq!(
            render_prompt(&service.assemble(None).unwrap()).unwrap(),
            "render 1"
        );
    }
}
