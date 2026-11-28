//! Mod registration and the ordered hook registry.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde_json::Value;

use super::matcher::{ENGINE_EVENTS, describe_matcher, event_matches, is_event_pattern};
use super::types::{HookMatcher, PluginOptions};

/// Errors classified by hook execution. The chain preserves Claude Code's
/// throw/timeout distinction; refusal is reported as a throw with its own text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HookError {
    Throw(String),
    Timeout(String),
    NoResult,
}

impl HookError {
    pub fn failure_kind(&self) -> &'static str {
        match self {
            Self::Timeout(_) => "timeout",
            Self::Throw(_) | Self::NoResult => "throw",
        }
    }
    pub fn message(&self) -> String {
        match self {
            Self::Throw(message) | Self::Timeout(message) => message.clone(),
            Self::NoResult => "returned no result".into(),
        }
    }
}

/// One run beneath the current hook. Cloning shares the same beneath-run state.
#[derive(Clone)]
pub struct HookNext {
    called: Arc<Mutex<bool>>,
    beneath: Arc<dyn Fn(Value) -> BoxFuture<'static, Result<Value, HookError>> + Send + Sync>,
}

impl HookNext {
    pub fn new(
        beneath: Arc<dyn Fn(Value) -> BoxFuture<'static, Result<Value, HookError>> + Send + Sync>,
    ) -> Self {
        Self {
            called: Arc::new(Mutex::new(false)),
            beneath,
        }
    }

    /// Run the hooks beneath, then the engine behavior. A second distinct run
    /// is rejected; the JavaScript bridge caches one Promise for repeated calls.
    pub async fn call(&self, input: Value) -> Result<Value, HookError> {
        {
            let mut called = self.called.lock().expect("hook next state poisoned");
            if *called {
                return Err(HookError::Throw("next was already called".into()));
            }
            *called = true;
        }
        (self.beneath)(input).await
    }
}

/// A native hook callback at the serialized JSON boundary.
///
/// The `$` mods API is supplied by the host-integration lane; this unit keeps
/// hook chaining, registration, matching, and serialized inputs exact behind
/// that narrow facade.
pub type HookCallback =
    Arc<dyn Fn(Value, HookNext) -> BoxFuture<'static, Result<Value, HookError>> + Send + Sync>;

pub type RegisterCallback =
    Arc<dyn Fn(On, PluginOptions) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

/// A mod after registration, with its chain order.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedMod {
    pub name: String,
    pub version: Option<String>,
    pub root: String,
    pub options: PluginOptions,
    /// Load order; hooks of an earlier mod run outside those of a later one.
    pub order: u64,
}

/// One `on(...)` registration.
#[derive(Clone)]
pub struct RegisteredHook {
    pub mod_: LoadedMod,
    pub event: String,
    pub matcher: Option<HookMatcher>,
    pub hook: HookCallback,
    pub catch_handler: Arc<Mutex<Option<HookCallback>>>,
    /// Failure kinds already reported for this hook; one line per kind until reload.
    pub reported: Arc<Mutex<HashSet<String>>>,
}

impl std::fmt::Debug for RegisteredHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegisteredHook")
            .field("mod", &self.mod_.name)
            .field("event", &self.event)
            .field("matcher", &self.matcher)
            .finish_non_exhaustive()
    }
}

/// Handle returned by `on`; attaching `.catch` mutates the shared registration.
pub struct HookRegistrationHandle {
    mod_name: String,
    event: String,
    catch_handler: Arc<Mutex<Option<HookCallback>>>,
}

impl HookRegistrationHandle {
    /// Attach the hook's error handler. The function type is enforced by Rust,
    /// so the JavaScript non-function TypeError cannot occur at this boundary.
    pub fn catch(&self, handler: HookCallback) {
        *self
            .catch_handler
            .lock()
            .expect("hook catch state poisoned") = Some(handler);
    }

    /// Validate a dynamically supplied handler boundary. Native callers should
    /// prefer [`Self::catch`], but host bridges use this exact error text.
    pub fn catch_type_error(&self) -> String {
        format!(
            "{}: on(\"{}\").catch needs a handler function",
            self.mod_name, self.event
        )
    }
}

/// The `on` function one `register` call receives.
#[derive(Clone)]
pub struct On {
    mod_: LoadedMod,
    hooks: Arc<Mutex<Vec<RegisteredHook>>>,
    unmatched: Arc<Mutex<HashSet<String>>>,
}

impl On {
    pub fn on(&self, event: &str, hook: HookCallback) -> Result<HookRegistrationHandle, String> {
        self.register(event, None, hook)
    }

    pub fn on_with_matcher(
        &self,
        event: &str,
        matcher: HookMatcher,
        hook: HookCallback,
    ) -> Result<HookRegistrationHandle, String> {
        self.register(event, Some(matcher), hook)
    }

    fn register(
        &self,
        event: &str,
        matcher: Option<HookMatcher>,
        hook: HookCallback,
    ) -> Result<HookRegistrationHandle, String> {
        if !is_event_pattern(event) {
            return Err(format!("{}: \"{event}\" is not an event", self.mod_.name));
        }
        if matcher.is_none() {
            let mut unmatched = self
                .unmatched
                .lock()
                .expect("unmatched hook state poisoned");
            if unmatched.contains(event) {
                return Err(format!(
                    "{}: on(\"{event}\") is registered twice without a matcher",
                    self.mod_.name
                ));
            }
            unmatched.insert(event.into());
        }
        let catch_handler = Arc::new(Mutex::new(None));
        let registered = RegisteredHook {
            mod_: self.mod_.clone(),
            event: event.into(),
            matcher,
            hook,
            catch_handler: catch_handler.clone(),
            reported: Arc::new(Mutex::new(HashSet::new())),
        };
        self.hooks
            .lock()
            .expect("hook registration state poisoned")
            .push(registered);
        Ok(HookRegistrationHandle {
            mod_name: self.mod_.name.clone(),
            event: event.into(),
            catch_handler,
        })
    }

    /// Exact validation wording for a dynamically typed bridge whose event
    /// argument is not a string literal. Native Rust callers cannot express it.
    pub fn event_type_error(&self) -> String {
        format!(
            "{}: the event name passed to on() is not a string literal",
            self.mod_.name
        )
    }

    /// Exact validation wording for a non-function hook at a dynamic bridge boundary.
    pub fn hook_type_error(&self, event: &str) -> String {
        format!("{}: on(\"{event}\") needs a hook function", self.mod_.name)
    }

    /// Exact validation wording for a non-object matcher at a dynamic bridge boundary.
    pub fn matcher_type_error(&self, event: &str) -> String {
        format!(
            "{}: on(\"{event}\") matcher must be an object",
            self.mod_.name
        )
    }
}

/// Create `on` and the registration list it appends to.
pub fn create_on(mod_: LoadedMod) -> (On, Arc<Mutex<Vec<RegisteredHook>>>) {
    let hooks = Arc::new(Mutex::new(Vec::new()));
    (
        On {
            mod_,
            hooks: hooks.clone(),
            unmatched: Arc::new(Mutex::new(HashSet::new())),
        },
        hooks,
    )
}

/// One mod as a native plugin defines it.
pub struct NativeModDefinition {
    pub name: String,
    pub version: Option<String>,
    pub root: Option<String>,
    pub options: PluginOptions,
    pub register: RegisterCallback,
}

fn valid_plugin_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// Run one mod's `register` and collect its hooks.
pub async fn register_mod(
    definition: NativeModDefinition,
    order: u64,
) -> Result<(LoadedMod, Vec<RegisteredHook>), String> {
    if !valid_plugin_name(&definition.name) {
        return Err(format!(
            "mod \"{}\" not loaded: a plugin name uses letters, digits, _ and - only",
            definition.name
        ));
    }
    let root = definition.root.unwrap_or_else(|| {
        std::env::current_dir()
            .map(|path| path.display().to_string())
            .unwrap_or_default()
    });
    let mod_ = LoadedMod {
        name: definition.name.clone(),
        version: definition.version,
        root,
        options: definition.options.clone(),
        order,
    };
    let (on, hooks) = create_on(mod_.clone());
    (definition.register)(on, definition.options)
        .await
        .map_err(|error| {
            format!(
                "{}: hooks module did not load: register threw {error}",
                definition.name
            )
        })?;
    Ok((
        mod_,
        hooks
            .lock()
            .expect("hook registration state poisoned")
            .clone(),
    ))
}

/// Mods ordered by load; hooks ordered by mod, then by registration.
#[derive(Default)]
pub struct HookRegistry {
    hooks: Vec<RegisteredHook>,
    mods: Vec<LoadedMod>,
}

impl HookRegistry {
    /// The loaded mods in load order.
    pub fn list(&self) -> &[LoadedMod] {
        &self.mods
    }

    /// Add one mod and its registrations; a mod of the same name must be removed first.
    pub fn add(&mut self, mod_: LoadedMod, hooks: Vec<RegisteredHook>) -> Result<(), String> {
        if self.mods.iter().any(|loaded| loaded.name == mod_.name) {
            return Err(format!(
                "hooks module {} not loaded: another plugin of that name loads first",
                mod_.name
            ));
        }
        self.mods.push(mod_);
        self.hooks.extend(hooks);
        Ok(())
    }

    /// Every registration in registration order, for integration inspection.
    pub fn hooks(&self) -> &[RegisteredHook] {
        &self.hooks
    }

    /// Drop one mod and its hooks.
    pub fn remove(&mut self, name: &str) {
        let Some(index) = self.mods.iter().position(|mod_| mod_.name == name) else {
            return;
        };
        let mod_ = self.mods.remove(index);
        self.hooks
            .retain(|hook| hook.mod_.order != mod_.order || hook.mod_.name != mod_.name);
    }

    /// Hooks whose pattern selects `event`, outermost first. Matchers are evaluated at run time.
    pub fn select(&self, event: &str, raised_by: Option<&LoadedMod>) -> Vec<RegisteredHook> {
        let mut selected = self
            .hooks
            .iter()
            .filter(|hook| {
                raised_by.is_none_or(|raised| hook.mod_.order < raised.order)
                    && event_matches(&hook.event, event)
            })
            .cloned()
            .collect::<Vec<_>>();
        selected.sort_by_key(|hook| hook.mod_.order);
        selected
    }

    /// Engine events one mod hooks by exact name that the host never raises, each once.
    pub fn unserved(&self, mod_: &LoadedMod, served: &HashSet<&str>) -> Vec<String> {
        let mut names = Vec::new();
        for hook in &self.hooks {
            if hook.mod_.name != mod_.name
                || !ENGINE_EVENTS.contains(&hook.event.as_str())
                || served.contains(hook.event.as_str())
                || names.contains(&hook.event)
            {
                continue;
            }
            names.push(hook.event.clone());
        }
        names
    }

    /// Event names with matchers, as `claude plugin validate` prints the `hooks:` line.
    pub fn describe(&self, mod_: &LoadedMod) -> String {
        self.hooks
            .iter()
            .filter(|hook| hook.mod_.name == mod_.name)
            .map(|hook| format!("{}{}", hook.event, describe_matcher(hook.matcher.as_ref())))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures::FutureExt;

    fn callback() -> HookCallback {
        Arc::new(|input, _next| async move { Ok(input) }.boxed())
    }

    fn definition(name: &str, register: RegisterCallback) -> NativeModDefinition {
        NativeModDefinition {
            name: name.into(),
            version: None,
            root: Some("/tmp/mod".into()),
            options: Default::default(),
            register,
        }
    }

    #[tokio::test]
    async fn register_rejects_bad_name_with_exact_wording() {
        let error = register_mod(
            definition("bad!", Arc::new(|_, _| async { Ok(()) }.boxed())),
            0,
        )
        .await
        .unwrap_err();
        assert_eq!(
            error,
            "mod \"bad!\" not loaded: a plugin name uses letters, digits, _ and - only"
        );
    }

    #[tokio::test]
    async fn duplicate_unmatched_event_is_rejected() {
        let register: RegisterCallback = Arc::new(|on, _| {
            async move {
                on.on("ui.render", callback())?;
                on.on("ui.render", callback()).map(|_| ())
            }
            .boxed()
        });
        let error = register_mod(definition("mine", register), 0)
            .await
            .unwrap_err();
        assert_eq!(
            error,
            "mine: hooks module did not load: register threw mine: on(\"ui.render\") is registered twice without a matcher"
        );
    }
}
