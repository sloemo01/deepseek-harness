//! Behavioral fixtures ported from `tests/realm.client.spec.ts` and
//! `tests/execution.client.spec.ts` over a synchronous mock platform DOM.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use dsh_prelude::futures::{executor::LocalPool, task::LocalSpawnExt};

use super::{
    AbortController, ScriptRealmId, ScriptRealmScript,
    dom::{
        DocumentDom, ExposedValue, FrameDom, PageDocumentDom, ScriptElementDom, WindowDom,
        WindowErrorEvent,
    },
    error::Cause,
    realm::{
        IFrameScriptRealm, IFrameScriptRealmOptions, ScriptRealmCreateOptions,
        create_iframe_script_realm_factory,
    },
};

// ---------------------------------------------------------------------------
// Mock platform DOM
// ---------------------------------------------------------------------------

const BASE_URI: &str = "http://localhost:3000/";

fn resolved(path: &str) -> String {
    super::url::resolve_url(BASE_URI, path).unwrap()
}

#[derive(Default)]
struct PageState {
    frames: Vec<MockFrame>,
    fail_body_append: bool,
}

#[derive(Clone, Default)]
struct MockPage {
    state: Rc<RefCell<PageState>>,
}

impl PageDocumentDom for MockPage {
    type Frame = MockFrame;

    fn base_uri(&self) -> String {
        BASE_URI.to_string()
    }

    fn create_iframe(&self) -> MockFrame {
        let frame = MockFrame {
            state: Rc::new(RefCell::new(FrameState {
                window: Some(MockWindow::default()),
                document: Some(MockDocument::default()),
                ..FrameState::default()
            })),
        };
        self.state.borrow_mut().frames.push(frame.clone());
        frame
    }

    fn append_to_body(&self, frame: &MockFrame) -> Result<(), Cause> {
        if self.state.borrow().fail_body_append {
            return Err(Cause::message("body append refused"));
        }
        frame.state.borrow_mut().connected = true;
        Ok(())
    }
}

#[derive(Default)]
struct FrameState {
    connected: bool,
    hidden: bool,
    tab_index: i32,
    aria_hidden: Option<String>,
    name: Option<String>,
    title: Option<String>,
    data_realm: Option<String>,
    window: Option<MockWindow>,
    document: Option<MockDocument>,
    fail_remove: bool,
}

#[derive(Clone, Default)]
struct MockFrame {
    state: Rc<RefCell<FrameState>>,
}

impl FrameDom for MockFrame {
    type Window = MockWindow;
    type Document = MockDocument;

    fn set_hidden(&self, hidden: bool) {
        self.state.borrow_mut().hidden = hidden;
    }
    fn set_tab_index(&self, index: i32) {
        self.state.borrow_mut().tab_index = index;
    }
    fn set_aria_hidden(&self, value: &str) {
        self.state.borrow_mut().aria_hidden = Some(value.to_string());
    }
    fn set_name(&self, name: &str) {
        self.state.borrow_mut().name = Some(name.to_string());
    }
    fn set_title(&self, title: &str) {
        self.state.borrow_mut().title = Some(title.to_string());
    }
    fn set_data_realm(&self, realm: &str) {
        self.state.borrow_mut().data_realm = Some(realm.to_string());
    }
    fn content_window(&self) -> Option<MockWindow> {
        self.state.borrow().window.clone()
    }
    fn content_document(&self) -> Option<MockDocument> {
        self.state.borrow().document.clone()
    }
    fn remove(&self) -> Result<(), Cause> {
        let mut state = self.state.borrow_mut();
        if state.fail_remove {
            return Err(Cause::message("frame removal refused"));
        }
        state.connected = false;
        Ok(())
    }
}

struct WindowState {
    bindings: HashMap<String, ExposedValue>,
    inherited: Vec<String>,
    extensible: bool,
    error_listeners: HashMap<u64, Rc<dyn Fn(WindowErrorEvent)>>,
    next_key: u64,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            bindings: HashMap::new(),
            // Ordinary global environment bindings such as Array live on the
            // window before any expose call.
            inherited: vec!["Array".to_string()],
            extensible: true,
            error_listeners: HashMap::new(),
            next_key: 0,
        }
    }
}

#[derive(Clone, Default)]
struct MockWindow {
    state: Rc<RefCell<WindowState>>,
}

impl MockWindow {
    fn fire_error(&self, event: WindowErrorEvent) {
        let listeners: Vec<Rc<dyn Fn(WindowErrorEvent)>> = self
            .state
            .borrow()
            .error_listeners
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener(WindowErrorEvent {
                filename: event.filename.clone(),
                message: event.message.clone(),
                error: event.error.clone(),
            });
        }
    }

    fn binding_value(&self, name: &str) -> Option<ExposedValue> {
        self.state.borrow().bindings.get(name).cloned()
    }
}

impl WindowDom for MockWindow {
    fn has_binding(&self, name: &str) -> bool {
        let state = self.state.borrow();
        state.bindings.contains_key(name) || state.inherited.iter().any(|n| n == name)
    }

    fn is_extensible(&self) -> bool {
        self.state.borrow().extensible
    }

    fn define_exposed_binding(&self, name: &str, value: ExposedValue) -> Result<(), Cause> {
        self.state
            .borrow_mut()
            .bindings
            .insert(name.to_string(), value);
        Ok(())
    }

    fn add_error_listener(&self, listener: Rc<dyn Fn(WindowErrorEvent)>) -> u64 {
        let mut state = self.state.borrow_mut();
        let key = state.next_key;
        state.next_key += 1;
        state.error_listeners.insert(key, listener);
        key
    }

    fn remove_error_listener(&self, key: u64) {
        self.state.borrow_mut().error_listeners.remove(&key);
    }
}

#[derive(Default)]
struct DocumentState {
    title: Option<String>,
    scripts: Vec<MockScript>,
    fail_append: bool,
    append_hook: Option<Rc<dyn Fn(MockScript)>>,
}

#[derive(Clone, Default)]
struct MockDocument {
    state: Rc<RefCell<DocumentState>>,
}

impl MockDocument {
    fn attached_scripts(&self) -> Vec<MockScript> {
        self.state
            .borrow()
            .scripts
            .iter()
            .filter(|s| s.is_connected())
            .cloned()
            .collect()
    }
}

impl DocumentDom for MockDocument {
    type Script = MockScript;

    fn set_title(&self, title: &str) {
        self.state.borrow_mut().title = Some(title.to_string());
    }

    fn create_script_element(&self) -> MockScript {
        let script = MockScript::default();
        self.state.borrow_mut().scripts.push(script.clone());
        script
    }

    fn append_to_head(&self, script: &MockScript) -> Result<(), Cause> {
        let (fail, hook) = {
            let state = self.state.borrow();
            (state.fail_append, state.append_hook.clone())
        };
        script.state.borrow_mut().connected = true;
        if let Some(hook) = hook {
            hook(script.clone());
        }
        if fail {
            script.state.borrow_mut().connected = false;
            return Err(Cause::message("script insertion refused"));
        }
        Ok(())
    }
}

#[derive(Default)]
struct ScriptState {
    connected: bool,
    async_: bool,
    src: String,
    load_listeners: HashMap<u64, Rc<dyn Fn()>>,
    error_listeners: HashMap<u64, Rc<dyn Fn(Cause)>>,
    next_key: u64,
}

#[derive(Clone, Default)]
struct MockScript {
    state: Rc<RefCell<ScriptState>>,
}

impl MockScript {
    fn fire_load(&self) {
        let listeners: Vec<Rc<dyn Fn()>> = self
            .state
            .borrow()
            .load_listeners
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener();
        }
    }

    fn fire_error(&self) {
        let listeners: Vec<Rc<dyn Fn(Cause)>> = self
            .state
            .borrow()
            .error_listeners
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener(Cause::message("script element error event"));
        }
    }

    fn listener_counts(&self) -> (usize, usize) {
        let state = self.state.borrow();
        (state.load_listeners.len(), state.error_listeners.len())
    }
}

impl ScriptElementDom for MockScript {
    fn set_async(&self, value: bool) {
        self.state.borrow_mut().async_ = value;
    }
    fn set_src(&self, src: &str) {
        self.state.borrow_mut().src = src.to_string();
    }
    fn resolved_src(&self) -> String {
        self.state.borrow().src.clone()
    }
    fn remove(&self) {
        self.state.borrow_mut().connected = false;
    }
    fn is_connected(&self) -> bool {
        self.state.borrow().connected
    }
    fn add_load_listener(&self, listener: Rc<dyn Fn()>) -> u64 {
        let mut state = self.state.borrow_mut();
        let key = state.next_key;
        state.next_key += 1;
        state.load_listeners.insert(key, listener);
        key
    }
    fn remove_load_listener(&self, key: u64) {
        self.state.borrow_mut().load_listeners.remove(&key);
    }
    fn add_error_listener(&self, listener: Rc<dyn Fn(Cause)>) -> u64 {
        let mut state = self.state.borrow_mut();
        let key = state.next_key;
        state.next_key += 1;
        state.error_listeners.insert(key, listener);
        key
    }
    fn remove_error_listener(&self, key: u64) {
        self.state.borrow_mut().error_listeners.remove(&key);
    }
}

// ---------------------------------------------------------------------------
// Harness driving the single-threaded async state machine
// ---------------------------------------------------------------------------

struct Harness {
    pool: LocalPool,
    page: MockPage,
}

fn harness() -> Harness {
    Harness {
        pool: LocalPool::new(),
        page: MockPage::default(),
    }
}

type Realm = IFrameScriptRealm<MockPage>;

type Outcome<T> = Rc<RefCell<Option<T>>>;

fn spawn<T: 'static>(
    harness: &mut Harness,
    future: impl std::future::Future<Output = T> + 'static,
) -> Outcome<T> {
    let outcome: Outcome<T> = Rc::new(RefCell::new(None));
    let capture = Rc::clone(&outcome);
    harness
        .pool
        .spawner()
        .spawn_local(async move {
            *capture.borrow_mut() = Some(future.await);
        })
        .unwrap();
    harness.pool.run_until_stalled();
    outcome
}

fn fixture(harness: &mut Harness) -> (Realm, AbortController, MockFrame) {
    fixture_with_id(harness, "execution")
}

fn fixture_with_id(harness: &mut Harness, id: &str) -> (Realm, AbortController, MockFrame) {
    let controller = AbortController::new();
    let factory = create_iframe_script_realm_factory(IFrameScriptRealmOptions {
        document: harness.page.clone(),
    });
    let realm = harness.pool.run_until(async {
        factory
            .create(ScriptRealmCreateOptions {
                id: ScriptRealmId(id.to_string()),
                signal: controller.signal(),
            })
            .await
            .unwrap()
    });
    let frame = harness.page.state.borrow().frames.last().unwrap().clone();
    (realm, controller, frame)
}

fn pending_script(realm: &Realm) -> MockScript {
    realm
        .document()
        .attached_scripts()
        .into_iter()
        .next()
        .expect("script was not appended")
}

fn marker(value: i32) -> ExposedValue {
    Rc::new(value)
}

// ---------------------------------------------------------------------------
// Fixtures from execution.client.spec.ts
// ---------------------------------------------------------------------------

#[test]
fn creates_an_environment_and_preserves_exposed_reference_identity() {
    let mut harness = harness();
    let (realm, _controller, frame) = fixture(&mut harness);
    {
        let state = frame.state.borrow();
        assert!(state.hidden);
        assert_eq!(state.tab_index, -1);
        assert_eq!(state.aria_hidden.as_deref(), Some("true"));
        assert_eq!(state.name.as_deref(), Some("realm-iframe-execution"));
        assert_eq!(state.title.as_deref(), Some("realm-iframe-execution"));
        assert_eq!(state.data_realm.as_deref(), Some("execution"));
    }
    assert_eq!(
        frame
            .state
            .borrow()
            .document
            .as_ref()
            .unwrap()
            .state
            .borrow()
            .title
            .as_deref(),
        Some("realm-iframe-execution")
    );

    let shared = marker(1);
    harness
        .pool
        .run_until(
            realm.expose(
                [("shared".to_string(), Rc::clone(&shared))]
                    .into_iter()
                    .collect(),
            ),
        )
        .unwrap();
    let installed = realm.window().binding_value("shared").unwrap();
    assert!(Rc::ptr_eq(&installed, &shared));

    // Exposing any pre-existing binding rejects before installing anything.
    let failure = harness
        .pool
        .run_until(
            realm.expose(
                [
                    ("another".to_string(), marker(1)),
                    ("shared".to_string(), marker(1)),
                ]
                .into_iter()
                .collect(),
            ),
        )
        .unwrap_err();
    assert_eq!(failure.stage, super::Stage::Expose);
    assert_eq!(failure.realm_id, ScriptRealmId("execution".into()));
    assert_eq!(
        failure.cause.unwrap().text(),
        "binding \"shared\" is reserved or already exists"
    );
    assert!(realm.window().binding_value("another").is_none());

    // Reserved names reject even when not yet present.
    let reserved = harness
        .pool
        .run_until(realm.expose([("document".to_string(), marker(1))].into_iter().collect()))
        .unwrap_err();
    assert_eq!(reserved.stage, super::Stage::Expose);
    assert_eq!(
        reserved.cause.unwrap().text(),
        "binding \"document\" is reserved or already exists"
    );
}

#[test]
fn reports_a_host_that_prevents_exposing_additional_globals() {
    let mut harness = harness();
    let (realm, _controller, _frame) = fixture(&mut harness);
    realm.window().state.borrow_mut().extensible = false;
    let failure = harness
        .pool
        .run_until(realm.expose([("shared".to_string(), marker(1))].into_iter().collect()))
        .unwrap_err();
    assert_eq!(failure.stage, super::Stage::Expose);
    assert_eq!(
        failure.cause.unwrap().text(),
        "ScriptRealm globals are not extensible"
    );
    assert!(realm.window().binding_value("shared").is_none());
}

#[test]
fn settles_loading_only_on_its_script_event_and_removes_the_carrier() {
    let mut harness = harness();
    let (realm, _controller, _frame) = fixture(&mut harness);
    let outcome = spawn(&mut harness, {
        let realm = realm.clone();
        async move {
            realm
                .execute(ScriptRealmScript {
                    url: "/plugin.js".into(),
                })
                .await
        }
    });
    let script = pending_script(&realm);
    assert_eq!(script.resolved_src(), resolved("/plugin.js"));
    assert!(script.state.borrow().async_);
    assert!(outcome.borrow().is_none());

    // An error event for an unrelated file does not settle the operation.
    realm.window().fire_error(WindowErrorEvent {
        filename: Some("https://unrelated.invalid/other.js".into()),
        message: "unrelated".into(),
        error: None,
    });
    harness.pool.run_until_stalled();
    assert!(outcome.borrow().is_none());

    script.fire_load();
    harness.pool.run_until_stalled();
    assert!(outcome.borrow_mut().take().unwrap().is_ok());
    assert!(!script.is_connected());
    assert!(realm.document().attached_scripts().is_empty());
}

#[test]
fn rejects_a_failed_script_fetch_and_removes_its_load_listeners() {
    let mut harness = harness();
    let (realm, _controller, _frame) = fixture(&mut harness);
    let outcome = spawn(&mut harness, {
        let realm = realm.clone();
        async move {
            realm
                .execute(ScriptRealmScript {
                    url: "/missing.js".into(),
                })
                .await
        }
    });
    let script = pending_script(&realm);
    script.fire_error();
    harness.pool.run_until_stalled();
    let failure = outcome.borrow_mut().take().unwrap().unwrap_err();
    assert_eq!(failure.stage, super::Stage::Execute);
    assert_eq!(
        failure.url.as_deref(),
        Some(resolved("/missing.js").as_str())
    );
    assert!(!script.is_connected());
    assert_eq!(script.listener_counts(), (0, 0));
    // A late load event does not disturb the settlement.
    script.fire_load();
    harness.pool.run_until_stalled();
}

#[test]
fn reports_matching_execution_errors_with_error_object_or_message() {
    for with_error in [true, false] {
        let mut harness = harness();
        let (realm, _controller, _frame) = fixture(&mut harness);
        let outcome = spawn(&mut harness, {
            let realm = realm.clone();
            async move {
                realm
                    .execute(ScriptRealmScript {
                        url: "/throws.js".into(),
                    })
                    .await
            }
        });
        let script = pending_script(&realm);
        realm.window().fire_error(WindowErrorEvent {
            filename: Some(script.resolved_src()),
            message: "script execution failed".into(),
            error: with_error.then(|| Cause::message("script execution failed")),
        });
        harness.pool.run_until_stalled();
        let failure = outcome.borrow_mut().take().unwrap().unwrap_err();
        assert_eq!(failure.stage, super::Stage::Execute);
        assert_eq!(failure.cause.unwrap().text(), "script execution failed");
        assert!(!script.is_connected());
    }
}

#[test]
fn reports_an_invalid_script_address_before_creating_a_carrier_element() {
    let mut harness = harness();
    let (realm, _controller, _frame) = fixture(&mut harness);
    let scripts_before = realm.document().state.borrow().scripts.len();
    let failure = harness
        .pool
        .run_until(realm.execute(ScriptRealmScript {
            url: "http://[".into(),
        }))
        .unwrap_err();
    assert_eq!(failure.stage, super::Stage::Execute);
    assert_eq!(failure.url.as_deref(), Some("http://["));
    assert_eq!(
        realm.document().state.borrow().scripts.len(),
        scripts_before
    );
}

#[test]
fn cleans_script_listeners_when_the_host_refuses_script_insertion() {
    let mut harness = harness();
    let (realm, _controller, _frame) = fixture(&mut harness);
    realm.document().state.borrow_mut().fail_append = true;
    let failure = harness
        .pool
        .run_until(realm.execute(ScriptRealmScript {
            url: "/blocked.js".into(),
        }))
        .unwrap_err();
    assert_eq!(failure.stage, super::Stage::Execute);
    assert_eq!(failure.cause.unwrap().text(), "script insertion refused");
    assert!(realm.document().attached_scripts().is_empty());
}

#[test]
fn cancels_pending_execution_on_dispose_and_rejects_more_work() {
    for action in ["abort", "dispose"] {
        let mut harness = harness();
        let (realm, controller, frame) = fixture(&mut harness);
        let first = spawn(&mut harness, {
            let realm = realm.clone();
            async move {
                realm
                    .execute(ScriptRealmScript {
                        url: "/first.js".into(),
                    })
                    .await
            }
        });
        let first_script = pending_script(&realm);
        let second = spawn(&mut harness, {
            let realm = realm.clone();
            async move {
                realm
                    .execute(ScriptRealmScript {
                        url: "/second.js".into(),
                    })
                    .await
            }
        });

        if action == "abort" {
            controller.abort(Some(Cause::message("caller cancelled")));
        } else {
            harness.pool.run_until(realm.dispose()).unwrap();
        }
        harness.pool.run_until_stalled();

        let first_failure = first.borrow_mut().take().unwrap().unwrap_err();
        assert_eq!(first_failure.stage, super::Stage::Execute);
        assert_eq!(
            first_failure.cause.unwrap().text(),
            if action == "abort" {
                "caller cancelled"
            } else {
                "ScriptRealm disposed"
            }
        );
        let second_failure = second.borrow_mut().take().unwrap().unwrap_err();
        assert_eq!(second_failure.stage, super::Stage::Execute);
        assert!(!frame.state.borrow().connected);
        assert!(!first_script.is_connected());

        // Late events cannot settle completed executions.
        first_script.fire_load();
        let expose_failure = harness
            .pool
            .run_until(realm.expose([("late".to_string(), marker(1))].into_iter().collect()))
            .unwrap_err();
        assert_eq!(expose_failure.stage, super::Stage::Expose);
        assert_eq!(
            expose_failure.message,
            "script-realms: \"execution\" is disposed"
        );
        let execute_failure = harness
            .pool
            .run_until(realm.execute(ScriptRealmScript {
                url: "/late.js".into(),
            }))
            .unwrap_err();
        assert_eq!(execute_failure.stage, super::Stage::Execute);
        assert_eq!(execute_failure.url.as_deref(), Some("/late.js"));

        // Repeated disposal shares the outcome.
        harness.pool.run_until(realm.dispose()).unwrap();
    }
}

#[test]
fn abort_cancels_pending_executions_through_the_signal_listener() {
    let mut harness = harness();
    let (realm, controller, frame) = fixture(&mut harness);
    let first = spawn(&mut harness, {
        let realm = realm.clone();
        async move {
            realm
                .execute(ScriptRealmScript {
                    url: "/first.js".into(),
                })
                .await
        }
    });
    controller.abort(Some(Cause::message("caller cancelled")));
    harness.pool.run_until_stalled();
    assert!(first.borrow_mut().take().unwrap().is_err());
    assert!(!frame.state.borrow().connected);
}

#[test]
fn retains_a_disposal_error_while_stopping_pending_work() {
    let mut harness = harness();
    let (realm, _controller, frame) = fixture(&mut harness);
    frame.state.borrow_mut().fail_remove = true;
    let outcome = harness.pool.run_until(realm.dispose());
    let failure = outcome.unwrap_err();
    assert_eq!(failure.stage, super::Stage::Dispose);
    assert_eq!(
        failure.cause.as_ref().unwrap().text(),
        "frame removal refused"
    );
    // Repeated disposal returns the retained failure.
    let repeated = harness.pool.run_until(realm.dispose());
    assert!(Rc::ptr_eq(&repeated.unwrap_err(), &failure));
    let late = harness
        .pool
        .run_until(realm.execute(ScriptRealmScript {
            url: "/late.js".into(),
        }))
        .unwrap_err();
    assert_eq!(late.stage, super::Stage::Execute);
}

#[test]
fn does_not_allocate_an_iframe_for_an_already_aborted_creation() {
    let mut harness = harness();
    let controller = AbortController::new();
    controller.abort(Some(Cause::message("cancel before allocation")));
    let factory = create_iframe_script_realm_factory(IFrameScriptRealmOptions {
        document: harness.page.clone(),
    });
    let failure = harness
        .pool
        .run_until(factory.create(ScriptRealmCreateOptions {
            id: ScriptRealmId("cancelled".into()),
            signal: controller.signal(),
        }))
        .unwrap_err();
    assert_eq!(failure.stage, super::Stage::Create);
    assert_eq!(failure.cause.unwrap().text(), "cancel before allocation");
    assert!(harness.page.state.borrow().frames.is_empty());
}

#[test]
fn removes_the_partially_created_frame_when_readiness_fails() {
    for failure_mode in ["window", "document", "cancel"] {
        let mut harness = harness();
        let controller = AbortController::new();
        // Arrange the fault before creation: the page nulls the object or the
        // controller aborts exactly at append time.
        struct FaultPage {
            inner: MockPage,
            mode: &'static str,
            controller: AbortController,
        }
        impl Clone for FaultPage {
            fn clone(&self) -> Self {
                Self {
                    inner: self.inner.clone(),
                    mode: self.mode,
                    controller: self.controller.clone(),
                }
            }
        }
        impl PageDocumentDom for FaultPage {
            type Frame = MockFrame;
            fn base_uri(&self) -> String {
                self.inner.base_uri()
            }
            fn create_iframe(&self) -> MockFrame {
                let frame = self.inner.create_iframe();
                match self.mode {
                    "window" => frame.state.borrow_mut().window = None,
                    "document" => frame.state.borrow_mut().document = None,
                    _ => {}
                }
                frame
            }
            fn append_to_body(&self, frame: &MockFrame) -> Result<(), Cause> {
                self.inner.append_to_body(frame)?;
                if self.mode == "cancel" {
                    self.controller
                        .abort(Some(Cause::message("cancel during readiness")));
                }
                Ok(())
            }
        }
        let page = FaultPage {
            inner: harness.page.clone(),
            mode: failure_mode,
            controller: controller.clone(),
        };
        let factory =
            create_iframe_script_realm_factory(IFrameScriptRealmOptions { document: page });
        let failure = harness
            .pool
            .run_until(factory.create(ScriptRealmCreateOptions {
                id: ScriptRealmId("not-ready".into()),
                signal: controller.signal(),
            }))
            .unwrap_err();
        assert_eq!(failure.stage, super::Stage::Create);
        let created = harness.page.state.borrow().frames.last().unwrap().clone();
        assert!(!created.state.borrow().connected);
    }
}

#[test]
fn rejects_direct_construction_after_caller_cancellation() {
    let harness = harness();
    let controller = AbortController::new();
    controller.abort(Some(Cause::message("cancelled")));
    let frame = harness.page.create_iframe();
    harness.page.append_to_body(&frame).unwrap();
    let window = frame.content_window().unwrap();
    let document = frame.content_document().unwrap();
    let failure = IFrameScriptRealm::new(
        frame,
        window,
        document,
        harness.page.clone(),
        ScriptRealmCreateOptions {
            id: ScriptRealmId("cancelled".into()),
            signal: controller.signal(),
        },
    )
    .unwrap_err();
    assert_eq!(failure.text(), "cancelled");
}

#[test]
fn retains_a_completed_load_if_the_inserting_carrier_subsequently_throws() {
    let mut harness = harness();
    let (realm, _controller, _frame) = fixture(&mut harness);
    realm.document().state.borrow_mut().fail_append = true;
    realm.document().state.borrow_mut().append_hook = Some(Rc::new(|script: MockScript| {
        script.fire_load();
    }));
    harness
        .pool
        .run_until(realm.execute(ScriptRealmScript {
            url: "/completed.js".into(),
        }))
        .unwrap();
    assert!(realm.document().attached_scripts().is_empty());
}

// ---------------------------------------------------------------------------
// Registration fixture from realm.client.spec.ts
// ---------------------------------------------------------------------------

#[test]
fn registering_the_provider_allocates_no_frame() {
    use super::ScriptRealmRegistrar;
    struct Registry {
        names: Vec<String>,
    }
    impl ScriptRealmRegistrar<MockPage> for Registry {
        fn register_iframe_factory(
            &mut self,
            name: &str,
            _factory: super::IFrameScriptRealmFactory<MockPage>,
        ) {
            self.names.push(name.to_string());
        }
    }
    let page = MockPage::default();
    let mut registry = Registry { names: vec![] };
    super::apply_client(&mut registry, page.clone());
    assert_eq!(registry.names, ["iframe"]);
    assert!(page.state.borrow().frames.is_empty());
}
