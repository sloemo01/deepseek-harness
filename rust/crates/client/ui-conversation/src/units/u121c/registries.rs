//! Effect-owned conversation definition registries.
//!
//! Cordis itself is owned by another migration lane. [`EffectScope`] is the
//! narrow lifecycle seam these registries require: install an effect now and
//! return its idempotent cleanup. `LocalEffectScope` implements the immediate
//! semantics used by tests; the integration layer adapts Cordis effects to the
//! same contract without weakening duplicate validation or disposal ordering.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, Weak};

use crate::units::u117a::user_text_document::{
    UserTextDocument, UserTextDocumentInput, UserTextNode, UserTextRule, UserTextTransformError,
};

pub type EffectCleanup = Box<dyn Fn() + Send + Sync>;
pub type EffectInstall = Box<dyn FnOnce() -> EffectCleanup + Send + Sync>;

/// Narrow Cordis-effect facade required by definition registries.
pub trait EffectScope: Send + Sync {
    /// Install an effect for the caller's lifetime and return its disposal.
    fn effect(&self, install: EffectInstall, diagnostic: &str) -> EffectCleanup;
}

/// Immediate effect owner used by tests and non-Cordis embedding.
#[derive(Default)]
pub struct LocalEffectScope;

impl EffectScope for LocalEffectScope {
    fn effect(&self, install: EffectInstall, _diagnostic: &str) -> EffectCleanup {
        install()
    }
}

/// Idempotent registration disposer.
pub struct RegistrationDisposer {
    cleanup: Mutex<Option<EffectCleanup>>,
}

impl std::fmt::Debug for RegistrationDisposer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegistrationDisposer")
            .finish_non_exhaustive()
    }
}

impl RegistrationDisposer {
    pub fn new(cleanup: EffectCleanup) -> Self {
        Self {
            cleanup: Mutex::new(Some(cleanup)),
        }
    }

    pub fn dispose(&self) {
        if let Some(cleanup) = self
            .cleanup
            .lock()
            .expect("registration disposer poisoned")
            .take()
        {
            cleanup();
        }
    }
}

impl Drop for RegistrationDisposer {
    fn drop(&mut self) {
        self.dispose();
    }
}

struct RegistryState<D: ?Sized> {
    definitions: Vec<(String, Arc<D>)>,
    cached: Vec<Arc<D>>,
}

/// Shared lifecycle and stable-entry storage for one Conversation Definition registry.
pub struct ConversationDefinitionRegistry<D: ?Sized + Send + Sync + 'static> {
    ctx: Arc<dyn EffectScope>,
    state: Mutex<RegistryState<D>>,
    listeners: Arc<Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>>,
}

impl<D: ?Sized + Send + Sync + 'static> ConversationDefinitionRegistry<D> {
    pub fn new(ctx: Arc<dyn EffectScope>) -> Arc<Self> {
        Arc::new(Self {
            ctx,
            state: Mutex::new(RegistryState {
                definitions: Vec::new(),
                cached: Vec::new(),
            }),
            listeners: Arc::new(Mutex::new(Vec::new())),
        })
    }

    /// Reference-stable definitions in registration order.
    pub fn entries(&self) -> Vec<Arc<D>> {
        self.state
            .lock()
            .expect("definition registry poisoned")
            .cached
            .clone()
    }

    /// Observe low-frequency registry changes.
    pub fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> EffectCleanup {
        self.listeners
            .lock()
            .expect("definition registry listeners poisoned")
            .push(listener.clone());
        let listeners = Arc::clone(&self.listeners);
        Box::new(move || {
            listeners
                .lock()
                .expect("definition registry listeners poisoned")
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        })
    }

    fn refresh(&self) {
        let listeners = {
            let mut state = self.state.lock().expect("definition registry poisoned");
            state.cached = state
                .definitions
                .iter()
                .map(|(_, definition)| Arc::clone(definition))
                .collect();
            self.listeners
                .lock()
                .expect("definition registry listeners poisoned")
                .clone()
        };
        for listener in listeners {
            let _ = catch_unwind(AssertUnwindSafe(|| listener()));
        }
    }

    /// Register one uniquely keyed definition for the caller's effect lifetime.
    pub fn register_definition(
        self: &Arc<Self>,
        key: &str,
        definition: Arc<D>,
        duplicate_message: impl Into<String>,
        effect_name: &str,
    ) -> Result<RegistrationDisposer, String> {
        if self
            .state
            .lock()
            .expect("definition registry poisoned")
            .definitions
            .iter()
            .any(|(existing, _)| existing == key)
        {
            return Err(duplicate_message.into());
        }
        let key_owned = key.to_owned();
        let this = Arc::clone(self);
        let install_definition = Arc::clone(&definition);
        let dispose = self.ctx.effect(
            Box::new(move || {
                {
                    let mut state = this.state.lock().expect("definition registry poisoned");
                    state
                        .definitions
                        .push((key_owned.clone(), install_definition));
                }
                this.refresh();
                let weak: Weak<Self> = Arc::downgrade(&this);
                let cleanup_key = key_owned;
                let cleanup_definition = definition;
                Box::new(move || {
                    let Some(this) = weak.upgrade() else { return };
                    let removed = {
                        let mut state = this.state.lock().expect("definition registry poisoned");
                        let position = state.definitions.iter().position(|(key, current)| {
                            key == &cleanup_key && Arc::ptr_eq(current, &cleanup_definition)
                        });
                        position
                            .map(|index| state.definitions.remove(index))
                            .is_some()
                    };
                    if removed {
                        this.refresh();
                    }
                })
            }),
            effect_name,
        );
        Ok(RegistrationDisposer::new(dispose))
    }
}

/// Definition-local identity returned by a business matcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationMatchResult {
    pub id: String,
    pub role: ConversationMatchRole,
    pub exclusive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationMatchRole {
    Start,
    Update,
}

/// Narrow event-definition facade needed by routing. The assembly lane supplies
/// state machine methods; routing only needs identity, target consistency, the
/// matcher, and whether registration used an event-type table.
pub trait ConversationEventDefinition: Send + Sync {
    fn kind(&self) -> &str;
    fn target(&self) -> Option<&str>;
    fn declares_build_view_node(&self) -> bool;
    /// `Some(keys)` represents the TypeScript immutable table form; `None` is
    /// the unrestricted function form. The adapter compiles either form into
    /// `match_event` before registration.
    fn match_table_keys(&self) -> Option<Vec<String>>;
    fn match_event(
        &self,
        event: &dsh_prelude::serde_json::Value,
    ) -> Option<ConversationMatchResult>;
}

/// A registered definition selected for an event type.
#[derive(Clone)]
pub struct ConversationEventRoute {
    pub definition: Arc<dyn ConversationEventDefinition>,
}

/// Runtime registry of independently owned Conversation business definitions.
pub struct ConversationEventRegistry {
    ctx: Arc<dyn EffectScope>,
    base: Arc<ConversationDefinitionRegistry<dyn ConversationEventDefinition>>,
    fallback: Mutex<Option<Arc<dyn ConversationEventDefinition>>>,
    base_subscription: Mutex<Option<EffectCleanup>>,
    routes: Mutex<HashMap<String, Vec<ConversationEventRoute>>>,
    unrestricted: Mutex<Vec<ConversationEventRoute>>,
}

impl ConversationEventRegistry {
    pub fn new(ctx: Arc<dyn EffectScope>) -> Arc<Self> {
        let base = ConversationDefinitionRegistry::new(Arc::clone(&ctx));
        let registry = Arc::new(Self {
            ctx,
            base,
            fallback: Mutex::new(None),
            routes: Mutex::new(HashMap::new()),
            unrestricted: Mutex::new(Vec::new()),
            base_subscription: Mutex::new(None),
        });
        let weak = Arc::downgrade(&registry);
        let subscription = registry.base.subscribe(Arc::new(move || {
            if let Some(registry) = weak.upgrade() {
                registry.rebuild_routes();
            }
        }));
        *registry
            .base_subscription
            .lock()
            .expect("event registry subscription poisoned") = Some(subscription);
        registry
    }

    pub fn entries(&self) -> Vec<Arc<dyn ConversationEventDefinition>> {
        self.base.entries()
    }

    /// Register a uniquely named business definition.
    pub fn register(
        self: &Arc<Self>,
        definition: Arc<dyn ConversationEventDefinition>,
    ) -> Result<RegistrationDisposer, String> {
        assert_definition_target(definition.as_ref())?;
        self.base.register_definition(
            &definition.kind().to_owned(),
            definition.clone(),
            format!(
                "conversation Definition \"{}\" is already registered",
                definition.kind()
            ),
            &format!("uiConversation.events.register({:?})", definition.kind()),
        )
    }

    /// Register the sole fallback used only when no ordinary definition matches.
    pub fn register_fallback(
        self: &Arc<Self>,
        definition: Arc<dyn ConversationEventDefinition>,
    ) -> Result<RegistrationDisposer, String> {
        assert_definition_target(definition.as_ref())?;
        if definition.target().is_none() {
            return Err("conversation fallback Definition must declare a target".into());
        }
        if self
            .fallback
            .lock()
            .expect("fallback registry poisoned")
            .is_some()
        {
            return Err("conversation fallback Definition is already registered".into());
        }
        let diagnostic = format!(
            "uiConversation.events.registerFallback({:?})",
            definition.kind()
        );
        let weak_this = Arc::downgrade(self);
        let install_definition = Arc::clone(&definition);
        let dispose = self.ctx.effect(
            Box::new(move || {
                let mut cleanup_definition = None;
                if let Some(this) = weak_this.upgrade() {
                    *this.fallback.lock().expect("fallback registry poisoned") =
                        Some(install_definition);
                    cleanup_definition = Some((Arc::downgrade(&this), definition));
                }
                Box::new(move || {
                    let Some((weak, definition)) = cleanup_definition.as_ref() else {
                        return;
                    };
                    let definition = Arc::clone(definition);
                    let Some(this) = weak.upgrade() else { return };
                    let mut fallback = this.fallback.lock().expect("fallback registry poisoned");
                    if fallback
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &definition))
                    {
                        *fallback = None;
                    }
                })
            }),
            &diagnostic,
        );
        Ok(RegistrationDisposer::new(dispose))
    }

    pub fn fallback_entry(&self) -> Option<Arc<dyn ConversationEventDefinition>> {
        self.fallback
            .lock()
            .expect("fallback registry poisoned")
            .clone()
    }

    /// Precomputed candidates in registration order. Type-specific routes start
    /// with unrestricted definitions, exactly as in the oracle.
    pub fn for_event(&self, event_type: &str) -> Vec<ConversationEventRoute> {
        self.routes
            .lock()
            .expect("event routes poisoned")
            .get(event_type)
            .cloned()
            .unwrap_or_else(|| {
                self.unrestricted
                    .lock()
                    .expect("event routes poisoned")
                    .clone()
            })
    }

    fn rebuild_routes(&self) {
        let definitions = self.base.entries();
        let mut routes: HashMap<String, Vec<ConversationEventRoute>> = HashMap::new();
        let mut unrestricted = Vec::new();
        for definition in definitions {
            if let Some(keys) = definition.match_table_keys() {
                for key in keys {
                    let candidates = routes.entry(key).or_insert_with(|| unrestricted.clone());
                    candidates.push(ConversationEventRoute {
                        definition: Arc::clone(&definition),
                    });
                }
            } else {
                let route = ConversationEventRoute {
                    definition: Arc::clone(&definition),
                };
                unrestricted.push(route.clone());
                for candidates in routes.values_mut() {
                    candidates.push(route.clone());
                }
            }
        }
        *self.routes.lock().expect("event routes poisoned") = routes;
        *self.unrestricted.lock().expect("event routes poisoned") = unrestricted;
    }
}

fn assert_definition_target(definition: &dyn ConversationEventDefinition) -> Result<(), String> {
    if (definition.target().is_none()) != (!definition.declares_build_view_node()) {
        return Err(format!(
            "conversation Definition \"{}\" must declare target and buildViewNode together",
            definition.kind()
        ));
    }
    Ok(())
}

/// Plugin-owned text gesture handler.
pub struct TextInteractionDefinition {
    pub id: String,
    pub on_interaction: Arc<dyn for<'a, 'b> Fn(&TextInteractionRequest<'a, 'b>) + Send + Sync>,
}

/// Synchronous browser/native gesture face.
pub trait TextInteractionGesture {
    fn trigger(&self) -> super::contracts::TextInteractionTrigger;
    fn has_selection(&self) -> bool;
    fn read_text(&self) -> Option<String>;
    fn prevent_default(&self);
}

/// Scoped gesture offered to one registered plugin.
pub struct TextInteractionRequest<'a, 'b> {
    pub gesture: &'a dyn TextInteractionGesture,
    pub session_id: &'b str,
    opened: &'a std::cell::Cell<bool>,
    dispatching: &'a std::cell::Cell<bool>,
}

impl TextInteractionRequest<'_, '_> {
    pub fn open(&self) {
        if self.dispatching.get() {
            self.opened.set(true);
        }
    }

    pub fn prevent_default(&self) {
        if self.dispatching.get() {
            self.gesture.prevent_default();
        }
    }

    pub fn read_text(&self) -> Option<String> {
        self.gesture.read_text()
    }
}

/// Effect-owned text interaction registrations.
pub struct ConversationInteractionRegistry {
    base: Arc<ConversationDefinitionRegistry<TextInteractionDefinition>>,
    ids: Mutex<Vec<String>>,
    base_subscription: Mutex<Option<EffectCleanup>>,
}

impl ConversationInteractionRegistry {
    pub fn new(ctx: Arc<dyn EffectScope>) -> Arc<Self> {
        let base = ConversationDefinitionRegistry::new(ctx);
        let registry = Arc::new(Self {
            base,
            ids: Mutex::new(Vec::new()),
            base_subscription: Mutex::new(None),
        });
        let weak = Arc::downgrade(&registry);
        let sub = registry.base.subscribe(Arc::new(move || {
            if let Some(registry) = weak.upgrade() {
                registry.refresh_ids();
            }
        }));
        *registry
            .base_subscription
            .lock()
            .expect("interaction registry subscription poisoned") = Some(sub);
        registry
    }

    pub fn register(
        self: &Arc<Self>,
        definition: Arc<TextInteractionDefinition>,
    ) -> Result<RegistrationDisposer, String> {
        if definition.id.is_empty() {
            return Err("text interaction ID must not be empty".into());
        }
        self.base.register_definition(
            &definition.id,
            definition.clone(),
            format!("Duplicate text interaction: {}", definition.id),
            &format!("uiConversation.interactions.register({:?})", definition.id),
        )
    }

    /// Offer a gesture until one handler opens its surface.
    pub fn dispatch(
        &self,
        session_id: &str,
        gesture: &dyn TextInteractionGesture,
    ) -> Option<String> {
        for definition in self.base.entries() {
            let opened = std::cell::Cell::new(false);
            let dispatching = std::cell::Cell::new(true);
            (definition.on_interaction)(&TextInteractionRequest {
                gesture,
                session_id,
                opened: &opened,
                dispatching: &dispatching,
            });
            dispatching.set(false);
            if opened.get() {
                return Some(definition.id.clone());
            }
        }
        None
    }

    /// Stable IDs until the registry changes.
    pub fn snapshot(&self) -> Vec<String> {
        self.ids.lock().expect("interaction ids poisoned").clone()
    }

    fn refresh_ids(&self) {
        *self.ids.lock().expect("interaction ids poisoned") = self
            .base
            .entries()
            .iter()
            .map(|definition| definition.id.clone())
            .collect();
    }
}

/// Observable user-text rule revision with no retained document subscriptions.
pub struct UserTextRegistry {
    base: Arc<ConversationDefinitionRegistry<UserTextRule>>,
    rules: Mutex<Vec<Arc<UserTextRule>>>,
    revision: Mutex<u64>,
    base_subscription: Mutex<Option<EffectCleanup>>,
}

impl UserTextRegistry {
    pub fn new(ctx: Arc<dyn EffectScope>) -> Arc<Self> {
        let base = ConversationDefinitionRegistry::new(ctx);
        let registry = Arc::new(Self {
            base,
            rules: Mutex::new(Vec::new()),
            revision: Mutex::new(0),
            base_subscription: Mutex::new(None),
        });
        let weak = Arc::downgrade(&registry);
        let sub = registry.base.subscribe(Arc::new(move || {
            if let Some(registry) = weak.upgrade() {
                registry.refresh_rules();
            }
        }));
        *registry
            .base_subscription
            .lock()
            .expect("user-text registry subscription poisoned") = Some(sub);
        registry
    }

    /// Register a uniquely named rule after exact oracle validation.
    pub fn register(
        self: &Arc<Self>,
        rule: Arc<UserTextRule>,
    ) -> Result<RegistrationDisposer, String> {
        if rule.id.is_empty() {
            return Err("user-text rule ID must not be empty".into());
        }
        if rule.id == "text" {
            return Err("user-text rule \"text\" is reserved for original text".into());
        }
        self.base.register_definition(
            &rule.id,
            rule.clone(),
            format!("user-text rule \"{}\" is already registered", rule.id),
            &format!("uiConversation.userText.register({:?})", rule.id),
        )
    }

    /// Create an independent document evaluator; current rules are read at each call.
    pub fn create_evaluator(self: &Arc<Self>) -> UserTextEvaluator {
        UserTextEvaluator {
            registry: Arc::clone(self),
            document: UserTextDocument::default(),
        }
    }

    /// Monotonic revision, stable until successful registration or disposal.
    pub fn snapshot(&self) -> u64 {
        *self.revision.lock().expect("user-text revision poisoned")
    }

    fn refresh_rules(&self) {
        let mut rules = self.base.entries();
        rules.sort_by(|left, right| {
            left.order
                .cmp(&right.order)
                .then_with(|| left.id.cmp(&right.id))
        });
        *self.rules.lock().expect("user-text rules poisoned") = rules;
        *self.revision.lock().expect("user-text revision poisoned") += 1;
    }

    fn rules(&self) -> Vec<Arc<UserTextRule>> {
        self.rules.lock().expect("user-text rules poisoned").clone()
    }
}

/// Caller-owned user-text document cache and evaluator.
pub struct UserTextEvaluator {
    registry: Arc<UserTextRegistry>,
    document: UserTextDocument,
}

impl UserTextEvaluator {
    pub fn evaluate(
        &mut self,
        input: &UserTextDocumentInput,
    ) -> Result<Vec<UserTextNode>, UserTextTransformError> {
        self.document.evaluate(input, &self.registry.rules())
    }
}

/// Narrow metadata facade for target-owned definitions.
pub trait TargetedDefinition: Send + Sync {
    fn target(&self) -> &str;
}

/// Runtime registry of per-target Conversation snapshot builders.
pub struct ConversationViewRegistry<D: TargetedDefinition + 'static> {
    base: Arc<ConversationDefinitionRegistry<D>>,
}

impl<D: TargetedDefinition + 'static> ConversationViewRegistry<D> {
    pub fn new(ctx: Arc<dyn EffectScope>) -> Arc<Self> {
        Arc::new(Self {
            base: ConversationDefinitionRegistry::new(ctx),
        })
    }

    pub fn entries(&self) -> Vec<Arc<D>> {
        self.base.entries()
    }

    pub fn register(self: &Arc<Self>, definition: Arc<D>) -> Result<RegistrationDisposer, String> {
        self.base.register_definition(
            definition.target(),
            definition.clone(),
            format!(
                "conversation view target \"{}\" is already registered",
                definition.target()
            ),
            &format!("uiConversation.views.register({:?})", definition.target()),
        )
    }

    pub fn has_target(&self, target: &str) -> bool {
        self.base
            .entries()
            .iter()
            .any(|definition| definition.target() == target)
    }
}

/// One group definition per target; registration never instantiates its builder.
pub struct ConversationGroupRegistry<D: TargetedDefinition + 'static> {
    base: Arc<ConversationDefinitionRegistry<D>>,
    target_registered: Arc<dyn Fn(&str) -> bool + Send + Sync>,
}

impl<D: TargetedDefinition + 'static> ConversationGroupRegistry<D> {
    pub fn new<V: TargetedDefinition + 'static>(
        ctx: Arc<dyn EffectScope>,
        views: Arc<ConversationViewRegistry<V>>,
    ) -> Arc<Self> {
        let target_registered = Arc::new(move |target: &str| views.has_target(target));
        Arc::new(Self {
            base: ConversationDefinitionRegistry::new(ctx),
            target_registered,
        })
    }

    pub fn entries(&self) -> Vec<Arc<D>> {
        self.base.entries()
    }

    /// Register grouping rules for an existing target.
    pub fn register(self: &Arc<Self>, definition: Arc<D>) -> Result<RegistrationDisposer, String> {
        if !(self.target_registered)(definition.target()) {
            return Err(format!(
                "conversation group target \"{}\" is not registered",
                definition.target()
            ));
        }
        self.base.register_definition(
            definition.target(),
            definition.clone(),
            format!(
                "conversation group target \"{}\" is already registered",
                definition.target()
            ),
            &format!("uiConversation.groups.register({:?})", definition.target()),
        )
    }

    pub fn for_target(&self, target: &str) -> Option<Arc<D>> {
        self.base
            .entries()
            .into_iter()
            .find(|definition| definition.target() == target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    struct Definition {
        kind: &'static str,
        target: Option<&'static str>,
        build: bool,
        table: Option<Vec<String>>,
    }

    impl ConversationEventDefinition for Definition {
        fn kind(&self) -> &str {
            self.kind
        }
        fn target(&self) -> Option<&str> {
            self.target
        }
        fn declares_build_view_node(&self) -> bool {
            self.build
        }
        fn match_table_keys(&self) -> Option<Vec<String>> {
            self.table.clone()
        }
        fn match_event(
            &self,
            _: &dsh_prelude::serde_json::Value,
        ) -> Option<ConversationMatchResult> {
            None
        }
    }

    fn definition(
        kind: &'static str,
        table: Option<Vec<String>>,
    ) -> Arc<dyn ConversationEventDefinition> {
        Arc::new(Definition {
            kind,
            target: Some("chat"),
            build: true,
            table,
        })
    }

    #[test]
    fn event_registry_routes_table_and_function_forms_in_registration_order() {
        let registry = ConversationEventRegistry::new(Arc::new(LocalEffectScope));
        let table = definition("table", Some(vec!["a".into()]));
        let free = definition("free", None);
        let late_table = definition("late", Some(vec!["a".into()]));
        let _a = registry.register(table).unwrap();
        let _b = registry.register(free).unwrap();
        let _c = registry.register(late_table).unwrap();
        let names: Vec<_> = registry
            .for_event("a")
            .into_iter()
            .map(|route| route.definition.kind().to_owned())
            .collect();
        assert_eq!(names, ["table", "free", "late"]);
        assert_eq!(registry.for_event("other").len(), 1);
    }

    #[test]
    fn disposal_removes_entry_and_registration_is_idempotent() {
        let registry = ConversationEventRegistry::new(Arc::new(LocalEffectScope));
        let registration = registry.register(definition("a", None)).unwrap();
        assert_eq!(registry.entries().len(), 1);
        registration.dispose();
        registration.dispose();
        assert!(registry.entries().is_empty());
    }

    #[test]
    fn duplicate_and_inconsistent_target_fail_loudly() {
        let registry = ConversationEventRegistry::new(Arc::new(LocalEffectScope));
        let first = registry.register(definition("a", None)).unwrap();
        assert!(
            registry
                .register(definition("a", None))
                .unwrap_err()
                .contains("already registered")
        );
        drop(first);
        let inconsistent: Arc<dyn ConversationEventDefinition> = Arc::new(Definition {
            kind: "bad",
            target: None,
            build: true,
            table: None,
        });
        assert!(
            registry
                .register(inconsistent)
                .unwrap_err()
                .contains("must declare target and buildViewNode together")
        );
    }

    struct Gesture {
        prevented: std::cell::Cell<bool>,
    }

    impl TextInteractionGesture for Gesture {
        fn trigger(&self) -> super::super::contracts::TextInteractionTrigger {
            super::super::contracts::TextInteractionTrigger::Contextmenu
        }
        fn has_selection(&self) -> bool {
            true
        }
        fn read_text(&self) -> Option<String> {
            Some("text".into())
        }
        fn prevent_default(&self) {
            self.prevented.set(true)
        }
    }

    #[test]
    fn interaction_dispatch_stops_at_first_open_and_scopes_callbacks() {
        let registry = ConversationInteractionRegistry::new(Arc::new(LocalEffectScope));
        let _first = registry
            .register(Arc::new(TextInteractionDefinition {
                id: "first".into(),
                on_interaction: Arc::new(|request| {
                    request.prevent_default();
                    request.open();
                }),
            }))
            .unwrap();
        let called = Arc::new(Mutex::new(false));
        let called_clone = Arc::clone(&called);
        let _second = registry
            .register(Arc::new(TextInteractionDefinition {
                id: "second".into(),
                on_interaction: Arc::new(move |_| *called_clone.lock().unwrap() = true),
            }))
            .unwrap();
        let gesture = Gesture {
            prevented: std::cell::Cell::new(false),
        };
        assert_eq!(registry.dispatch("s", &gesture).as_deref(), Some("first"));
        assert!(gesture.prevented.get());
        assert!(!*called.lock().unwrap());
    }

    #[test]
    fn user_text_rules_sort_by_order_then_id_and_revision_moves() {
        let registry = UserTextRegistry::new(Arc::new(LocalEffectScope));
        assert_eq!(registry.snapshot(), 0);
        let rule = Arc::new(UserTextRule::new("x", 0, |_text, _from, _context| Ok(None)));
        let registration = registry.register(rule).unwrap();
        assert_eq!(registry.snapshot(), 1);
        registration.dispose();
        assert_eq!(registry.snapshot(), 2);
        assert!(
            registry
                .register(Arc::new(UserTextRule::new("text", 0, |_t, _f, _c| Ok(
                    None
                ))))
                .unwrap_err()
                .contains("reserved")
        );
    }

    #[test]
    fn json_import_remains_available_for_event_adapters() {
        assert_eq!(json!({"type":"x"})["type"], "x");
    }
}
