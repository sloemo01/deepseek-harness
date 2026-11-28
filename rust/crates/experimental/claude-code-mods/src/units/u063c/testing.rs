//! Native mod test kit in the shape of `claude-code/testing`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dsh_prelude::futures::FutureExt;
use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde_json::{Value, json};

use super::chain::{CoreCallback, dispatch};
use super::elements::{TreePattern, UiElement, UiNode, find_all, render_text, tree_problem};
use super::module::{HookError, HookRegistry, LoadedMod, NativeModDefinition, register_mod};
use super::types::{
    CommandRunInput, CommandRunResult, PromptOrigin, PromptSubmitInput, SessionEndInput,
    SessionEndReason, SessionStartInput, ToolCallInput, TurnCompleteInput, TurnCompleteReason,
    TurnStartInput,
};

/// A stub answering one event in the engine's place. For an engine event it
/// returns that event's result; for a mods API call it returns `{ value }` or `{ deny }`.
///
/// The `$` API argument is a cross-lane host facade; this native registry test
/// kit invokes stubs at the serialized event boundary and documents that narrow
/// integration seam rather than emulating JavaScript.
pub type StubHook = Arc<dyn Fn(Value) -> BoxFuture<'static, Result<Value, String>> + Send + Sync>;

pub type SyncStubHook = Arc<dyn Fn(Value) -> Result<Value, String> + Send + Sync>;

pub fn sync_stub(hook: SyncStubHook) -> StubHook {
    Arc::new(move |input| {
        let hook = hook.clone();
        async move { hook(input) }.boxed()
    })
}

#[derive(Default)]
pub struct ModTestKitOptions {
    pub budget_ms: Option<u64>,
}

/// What `$.ui.mount` takes.
#[derive(Clone, Debug)]
pub struct MountArgs {
    /// Accepted for source compatibility; every loaded mod's hooks run in chain order.
    pub plugin: Option<String>,
    /// Accepted for source compatibility.
    pub surface: Option<String>,
    pub component: super::types::UiComponent,
    pub request_id: Option<String>,
    pub props: Option<std::collections::BTreeMap<String, Value>>,
}

/// A found element with the actions a test takes on it.
pub struct MountedElement {
    pub element: UiElement,
    pub text: String,
    redraw: Arc<dyn Fn() -> BoxFuture<'static, Result<UiNode, String>> + Send + Sync>,
}

impl MountedElement {
    pub fn kind(&self) -> super::elements::UiElementKind {
        self.element.kind
    }

    /// Run a Button's `onPress` and redraw.
    pub async fn press(&self) -> Result<(), String> {
        if self.element.kind != super::elements::UiElementKind::Button
            || self.element.on_press.is_none()
        {
            return Err(format!(
                "press() needs a Button with onPress, not a {:?}",
                self.element.kind
            ));
        }
        if let Some(on_press) = &self.element.on_press {
            on_press();
        }
        (self.redraw)().await.map(|_| ())
    }
}

/// A mounted surface: every read renders afresh through the mods' `ui.render` hooks.
pub struct MountedSurface {
    key: String,
    mounted: Arc<Mutex<std::collections::HashSet<String>>>,
    redraw: Arc<dyn Fn() -> BoxFuture<'static, Result<UiNode, String>> + Send + Sync>,
}

impl MountedSurface {
    pub async fn tree(&self) -> Result<UiNode, String> {
        (self.redraw)().await
    }

    pub async fn text(&self) -> Result<String, String> {
        Ok(render_text(&(self.redraw)().await?))
    }

    pub async fn find(&self, pattern: &TreePattern) -> Result<Option<MountedElement>, String> {
        Ok(self.find_all(pattern).await?.into_iter().next())
    }

    pub async fn find_all(&self, pattern: &TreePattern) -> Result<Vec<MountedElement>, String> {
        let tree = (self.redraw)().await?;
        Ok(find_all(&tree, pattern)
            .into_iter()
            .cloned()
            .map(|element| {
                let text = render_text(&UiNode::element(element.clone()));
                MountedElement {
                    element,
                    text,
                    redraw: self.redraw.clone(),
                }
            })
            .collect())
    }

    pub async fn unmount(self) {
        self.mounted
            .lock()
            .expect("mounted surface state poisoned")
            .remove(&self.key);
    }
}

/// A loaded test kit.
pub struct ModTestKit {
    stubs: Arc<Mutex<HashMap<String, StubHook>>>,
    registry: Arc<Mutex<HookRegistry>>,
    reports: Arc<Mutex<Vec<String>>>,
    budget: Duration,
    mounted: Arc<Mutex<std::collections::HashSet<String>>>,
    calls: Mutex<u64>,
}

impl ModTestKit {
    /// Register a stub that answers `event` beneath every mod.
    pub fn on(&self, event: &str, stub: StubHook) {
        self.stubs
            .lock()
            .expect("test kit stub state poisoned")
            .insert(event.into(), stub);
    }

    /// Raise any event through the mods; a stub, built-in default, or exact
    /// `no implementation for <event>` error answers at the bottom.
    pub async fn raise(&self, event: &str, input: Value) -> Result<Value, HookError> {
        let hooks = self
            .registry
            .lock()
            .expect("test kit registry poisoned")
            .select(event, None);
        let stubs = self.stubs.clone();
        let reports = self.reports.clone();
        let event_owned = event.to_owned();
        let core: CoreCallback = Arc::new(move |input| {
            let stubs = stubs.clone();
            let event = event_owned.clone();
            async move {
                let stub = stubs
                    .lock()
                    .expect("test kit stub state poisoned")
                    .get(&event)
                    .cloned();
                if let Some(stub) = stub {
                    let answer = stub(input)
                        .await
                        .map_err(|error| HookError::Throw(format!("{event}: {error}")))?;
                    if !matches!(answer, Value::Null | Value::Array(_) | Value::Object(_)) {
                        return Err(HookError::Throw(format!(
                            "{event}: the stub returned no result"
                        )));
                    }
                    return Ok(answer);
                }
                default_engine_answer(&event, &input)
                    .ok_or_else(|| HookError::Throw(format!("no implementation for {event}")))
            }
            .boxed()
        });
        dispatch(event, input, hooks, self.budget, core, None, move |line| {
            reports
                .lock()
                .expect("test kit report state poisoned")
                .push(line.into());
        })
        .await
    }

    pub fn reports(&self) -> Vec<String> {
        self.reports
            .lock()
            .expect("test kit report state poisoned")
            .clone()
    }

    pub fn mods(&self) -> Vec<LoadedMod> {
        self.registry
            .lock()
            .expect("test kit registry poisoned")
            .list()
            .to_vec()
    }

    async fn render(&self, args: &MountArgs) -> Result<UiNode, String> {
        let props = args.props.clone().unwrap_or_default();
        let columns = props
            .get("bodyColumns")
            .and_then(Value::as_u64)
            .unwrap_or(80) as u32;
        let input = super::types::UiRenderInput {
            component: args.component,
            surface: args
                .request_id
                .clone()
                .unwrap_or_else(|| format!("{:?}", args.component)),
            request_id: args.request_id.clone(),
            props,
            viewport: super::types::UiViewport {
                columns,
                rows: None,
            },
        };
        let value = self
            .raise(
                "ui.render",
                serde_json::to_value(input).map_err(|error| error.to_string())?,
            )
            .await
            .map_err(|error| error.message())?;
        // The native chain boundary is JSON, while ui.render's answer is a
        // typed tree. Test mods that use the native kit return a sentinel object
        // containing the text they draw; integration hosts use typed hooks directly.
        let tree = if value.is_null() {
            UiNode::Empty
        } else if let Some(text) = value.get("text").and_then(Value::as_str) {
            UiNode::text(text)
        } else {
            return Err("ui.render returned a tree that does not validate: a tree node is object, not an element, text, or a list of them".into());
        };
        if let Some(problem) = tree_problem(&tree) {
            return Err(format!(
                "ui.render returned a tree that does not validate: {problem}"
            ));
        }
        Ok(tree)
    }

    /// Mount one surface.
    pub async fn mount(&self, args: MountArgs) -> Result<MountedSurface, String> {
        let key = args
            .request_id
            .clone()
            .unwrap_or_else(|| format!("{:?}", args.component));
        if !self
            .mounted
            .lock()
            .expect("mounted surface state poisoned")
            .insert(key.clone())
        {
            return Err(format!("surface {key} is already mounted"));
        }
        let kit = self.clone_for_render();
        let args = Arc::new(args);
        let redraw: Arc<dyn Fn() -> BoxFuture<'static, Result<UiNode, String>> + Send + Sync> =
            Arc::new(move || {
                let kit = kit.clone();
                let args = args.clone();
                async move { kit.render(&args).await }.boxed()
            });
        redraw().await?;
        Ok(MountedSurface {
            key,
            mounted: self.mounted.clone(),
            redraw,
        })
    }

    fn clone_for_render(&self) -> ModTestKitRender {
        ModTestKitRender {
            stubs: self.stubs.clone(),
            registry: self.registry.clone(),
            reports: self.reports.clone(),
            budget: self.budget,
        }
    }

    pub async fn tool_call(&self, mut input: Value) -> Result<Value, HookError> {
        let call = {
            let mut calls = self.calls.lock().expect("test kit call counter poisoned");
            *calls += 1;
            format!("test-{}", *calls)
        };
        if let Some(object) = input.as_object_mut() {
            object.insert("tool_use_id".into(), json!(call));
        }
        self.raise("tool.call", input).await
    }

    /// Raise `command.run` with the kit's composer origin.
    pub async fn command_run(
        &self,
        command: &str,
        args: &str,
    ) -> Result<CommandRunResult, HookError> {
        let input = default_command_run(command, args);
        let value = self
            .raise(
                "command.run",
                serde_json::to_value(input).map_err(|e| HookError::Throw(e.to_string()))?,
            )
            .await?;
        serde_json::from_value(value).map_err(|error| HookError::Throw(error.to_string()))
    }

    /// Raise `prompt.submit` with the kit's defaults overlaid by `input` fields.
    pub async fn prompt_submit(&self, input: PromptSubmitInput) -> Result<Value, HookError> {
        self.raise(
            "prompt.submit",
            serde_json::to_value(input).map_err(|e| HookError::Throw(e.to_string()))?,
        )
        .await
    }

    pub async fn session_start(&self, input: SessionStartInput) -> Result<Value, HookError> {
        self.raise(
            "session.start",
            serde_json::to_value(input).map_err(|e| HookError::Throw(e.to_string()))?,
        )
        .await
    }

    pub async fn session_end(&self, input: SessionEndInput) -> Result<Value, HookError> {
        self.raise(
            "session.end",
            serde_json::to_value(input).map_err(|e| HookError::Throw(e.to_string()))?,
        )
        .await
    }

    pub async fn turn_start(&self, input: TurnStartInput) -> Result<Value, HookError> {
        self.raise(
            "turn.start",
            serde_json::to_value(input).map_err(|e| HookError::Throw(e.to_string()))?,
        )
        .await
    }

    pub async fn turn_complete(&self, input: TurnCompleteInput) -> Result<Value, HookError> {
        self.raise(
            "turn.complete",
            serde_json::to_value(input).map_err(|e| HookError::Throw(e.to_string()))?,
        )
        .await
    }

    /// Drop every registration. Native timer ownership is in the host facade;
    /// closing the registry is the observable test-kit disposal here.
    pub async fn dispose(self) {}
}

#[derive(Clone)]
struct ModTestKitRender {
    stubs: Arc<Mutex<HashMap<String, StubHook>>>,
    registry: Arc<Mutex<HookRegistry>>,
    reports: Arc<Mutex<Vec<String>>>,
    budget: Duration,
}

impl ModTestKitRender {
    async fn render(&self, args: &MountArgs) -> Result<UiNode, String> {
        // Reuse one transient kit view; it shares every piece of mutable state.
        let kit = ModTestKit {
            stubs: self.stubs.clone(),
            registry: self.registry.clone(),
            reports: self.reports.clone(),
            budget: self.budget,
            mounted: Arc::new(Mutex::new(Default::default())),
            calls: Mutex::new(0),
        };
        kit.render(args).await
    }
}

/// In-memory `$.store` backing returned by [`mock_store`].
pub type MemoryStore = Arc<Mutex<HashMap<String, Value>>>;

/// Answer `$.store` from an in-memory map and return the live map.
pub fn mock_store(kit: &ModTestKit, initial: HashMap<String, Value>) -> MemoryStore {
    let saved: MemoryStore = Arc::new(Mutex::new(initial));
    for event in ["store.get", "store.set", "store.delete", "store.keys"] {
        let saved = saved.clone();
        kit.on(
            event,
            sync_stub(Arc::new(move |input| {
                let key = input.get("key").and_then(Value::as_str).unwrap_or("");
                match event {
                    "store.get" => Ok(json!({"value": saved.lock().unwrap().get(key).cloned().unwrap_or(Value::Null)})),
                    "store.set" => {
                        saved.lock().unwrap().insert(key.into(), input.get("value").cloned().unwrap_or(Value::Null));
                        Ok(json!({"value": null}))
                    }
                    "store.delete" => {
                        saved.lock().unwrap().remove(key);
                        Ok(json!({"value": null}))
                    }
                    _ => Ok(json!({"value": saved.lock().unwrap().keys().cloned().collect::<Vec<_>>() })),
                }
            })),
        );
    }
    saved
}

/// In-memory environment backing returned by [`mock_env`].
pub type MemoryEnv = Arc<Mutex<HashMap<String, Option<String>>>>;

/// Answer `$.env.get` from fixed variables and record `$.env.set` writes.
pub fn mock_env(kit: &ModTestKit, variables: HashMap<String, String>) -> MemoryEnv {
    let env: MemoryEnv = Arc::new(Mutex::new(
        variables
            .into_iter()
            .map(|(name, value)| (name, Some(value)))
            .collect(),
    ));
    for event in ["env.get", "env.set"] {
        let env = env.clone();
        kit.on(
            event,
            sync_stub(Arc::new(move |input| {
                let name = input.get("name").and_then(Value::as_str).unwrap_or("");
                if event == "env.get" {
                    Ok(json!({"value": env.lock().unwrap().get(name).cloned().flatten()}))
                } else {
                    let value = input
                        .get("value")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    env.lock().unwrap().insert(name.into(), value);
                    Ok(json!({"value": null}))
                }
            })),
        );
    }
    env
}

/// Settable test clock returned by [`mock_clock`].
#[derive(Clone)]
pub struct TestClock {
    now: Arc<Mutex<u64>>,
}

impl TestClock {
    pub fn now(&self) -> u64 {
        *self.now.lock().expect("test clock poisoned")
    }
    pub fn advance(&self, ms: u64) {
        *self.now.lock().expect("test clock poisoned") += ms;
    }
}

/// Answer `$.clock.now` from a settable instant and `$.clock.sleep` at once, advancing it.
pub fn mock_clock(kit: &ModTestKit, start_at: u64) -> TestClock {
    let clock = TestClock {
        now: Arc::new(Mutex::new(start_at)),
    };
    kit.on(
        "clock.now",
        sync_stub(Arc::new({
            let clock = clock.clone();
            move |_| Ok(json!({"value": clock.now()}))
        })),
    );
    kit.on(
        "clock.sleep",
        sync_stub(Arc::new({
            let clock = clock.clone();
            move |input| {
                clock.advance(input.get("ms").and_then(Value::as_u64).unwrap_or(0));
                Ok(json!({"value": null}))
            }
        })),
    );
    clock
}

fn default_engine_answer(event: &str, input: &Value) -> Option<Value> {
    match event {
        "session.start" => Some(json!({"cwd": input.get("cwd").cloned().unwrap_or(Value::Null)})),
        "session.end" => {
            Some(json!({"sessionId": input.get("sessionId").cloned().unwrap_or(Value::Null)}))
        }
        "turn.start" => {
            Some(json!({"turnId": input.get("turnId").cloned().unwrap_or(Value::Null)}))
        }
        "turn.complete" => Some(json!({"text":""})),
        "prompt.submit" => {
            let mut answer = json!({"text": input.get("text").cloned().unwrap_or(Value::Null)});
            if let Some(context) = input.get("context") {
                answer["context"] = context.clone();
            }
            Some(answer)
        }
        "command.run" => Some(json!({})),
        "ui.render" => Some(Value::Null),
        "ui.invalidate" | "ui.close" => Some(json!({"value": null})),
        "ui.open" => Some(
            json!({"value":{"id": input.get("id").cloned().unwrap_or(Value::Null), "isPlaced": false}}),
        ),
        _ => None,
    }
}

/// Load mods for a test and return the kit, with every mod's `register` already run.
pub async fn create_mod_test_kit(
    mods: Vec<NativeModDefinition>,
    options: ModTestKitOptions,
) -> Result<ModTestKit, String> {
    let registry = Arc::new(Mutex::new(HookRegistry::default()));
    for (order, definition) in mods.into_iter().enumerate() {
        let (mod_, hooks) = register_mod(definition, order as u64).await?;
        registry
            .lock()
            .expect("test kit registry poisoned")
            .add(mod_, hooks)?;
    }
    Ok(ModTestKit {
        stubs: Arc::new(Mutex::new(HashMap::new())),
        registry,
        reports: Arc::new(Mutex::new(Vec::new())),
        budget: Duration::from_millis(options.budget_ms.unwrap_or(5_000)),
        mounted: Arc::new(Mutex::new(Default::default())),
        calls: Mutex::new(0),
    })
}

/// Typed input constructors mirroring the kit's engine raiser defaults.
pub fn default_session_start() -> SessionStartInput {
    SessionStartInput {
        cwd: std::env::current_dir()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        surface: None,
        is_interactive: true,
    }
}

pub fn default_session_end() -> SessionEndInput {
    SessionEndInput {
        reason: SessionEndReason::Other,
        session_id: "test".into(),
    }
}

pub fn default_turn_start(turn_id: impl Into<String>) -> TurnStartInput {
    TurnStartInput {
        text: String::new(),
        turn_id: turn_id.into(),
        agent_id: None,
    }
}

pub fn default_turn_complete() -> TurnCompleteInput {
    TurnCompleteInput {
        turn_id: "1".into(),
        answer: String::new(),
        duration_ms: 0,
        is_aborted: false,
        reason: TurnCompleteReason::Answer,
        agent_id: None,
        usage: None,
    }
}

pub fn default_prompt_submit(text: impl Into<String>) -> PromptSubmitInput {
    PromptSubmitInput {
        text: text.into(),
        context: None,
        turn_id: None,
        wait: false,
        origin: PromptOrigin::Composer,
    }
}

pub fn default_command_run(command: impl Into<String>, args: impl Into<String>) -> CommandRunInput {
    CommandRunInput {
        command: command.into(),
        args: args.into(),
        origin: PromptOrigin::Composer,
    }
}

pub fn default_tool_call(tool: impl Into<String>) -> ToolCallInput {
    ToolCallInput {
        tool: tool.into(),
        tool_use_id: "test-1".into(),
        agent_id: None,
        arguments: Default::default(),
    }
}

// Typed result names re-exported for test authors.
pub type KitCommandRunResult = CommandRunResult;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn default_prompt_answer_is_echoed() {
        let kit = create_mod_test_kit(Vec::new(), Default::default())
            .await
            .unwrap();
        let answer = kit
            .raise("prompt.submit", json!({"text":"hello","wait":false}))
            .await
            .unwrap();
        assert_eq!(answer["text"], "hello");
    }

    #[tokio::test]
    async fn unknown_event_has_exact_error() {
        let kit = create_mod_test_kit(Vec::new(), Default::default())
            .await
            .unwrap();
        let error = kit.raise("missing.event", json!({})).await.unwrap_err();
        assert_eq!(error.message(), "no implementation for missing.event");
    }
}
