//! Client Console observation shared by every active DevTools Runtime session.
//!
//! Port of `client/cdp/console.ts`. The browser `console` object hooks and global
//! error listeners are JavaScript-realm effects; they sit behind the narrow
//! [`ClientConsolePlatform`] facade so the session fan-out state machine, method
//! table, assert semantics, and failure containment stay platform-neutral and
//! testable. The integrator binds the realm-side hooks (or the embedded realm
//! worker) to this facade.
//!
//! Cross-lane facades: `ClientRuntimeExecutor` and `ClientScriptKeyResolver` belong
//! to u062a (`client/cdp/runtime.ts`, `client/cdp/stack.ts`); only the narrow
//! methods used here are declared.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use crate::units::u046a::cdp::RuntimeConsoleType;
use crate::units::u046a::ids::ClientRuntimeSessionId;
use crate::units::u047a::console_frames::ClientConsoleBackendEvent;

/// Describe browser-side Console observation.
pub fn console_bridge_capability() -> crate::units::u047a::console_frames::ClientConsoleCapability {
    crate::units::u047a::console_frames::ClientConsoleCapability {}
}

/// Receives one Console event whose object handles belong to the given session.
pub type ClientConsoleSink =
    Arc<dyn Fn(&ClientRuntimeSessionId, &ClientConsoleBackendEvent) + Send + Sync>;

/// Narrow executor seam used by Console observation.
///
/// Cross-lane facade for u062a's `ClientRuntimeExecutor`: the implementation owns
/// the session object table and constructs events with session-local handles.
pub trait ClientConsoleRuntime: Send + Sync {
    /// Release every object retained under one DevTools object group.
    fn release_object_group(&self, session_id: &ClientRuntimeSessionId, group: &str);

    /// Build one Console API event retaining argument objects for the session.
    fn console_event(
        &self,
        session_id: &ClientRuntimeSessionId,
        kind: RuntimeConsoleType,
        arguments: &[ClientConsoleValue],
        timestamp: f64,
        stack_trace: Option<crate::units::u046a::cdp::RuntimeStackTrace>,
    ) -> Result<ClientConsoleBackendEvent, String>;

    /// Build one uncaught-exception event retaining the error object for the session.
    fn exception_event(
        &self,
        session_id: &ClientRuntimeSessionId,
        error: &ClientConsoleValue,
        timestamp: f64,
        stack_trace: Option<crate::units::u046a::cdp::RuntimeStackTrace>,
    ) -> Result<ClientConsoleBackendEvent, String>;
}

/// Opaque realm value passed through Console observation. Realm-side executors
/// interpret the contents; the observer never inspects them.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientConsoleValue(pub dsh_prelude::serde_json::Value);

/// Platform hook seam for the realm `console` object and global error listeners.
pub trait ClientConsolePlatform: Send + Sync {
    /// Install one console-method wrapper, returning a disposer restoring the original.
    fn hook_method(
        &self,
        name: &str,
        wrapper: Box<dyn Fn(Vec<ClientConsoleValue>) + Send + Sync>,
    ) -> Option<Box<dyn FnOnce() + Send>>;

    /// Subscribe to uncaught realm errors (`error` events).
    fn on_error(
        &self,
        listener: Box<dyn Fn(ClientConsoleValue) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send>;

    /// Subscribe to unhandled promise rejections.
    fn on_unhandled_rejection(
        &self,
        listener: Box<dyn Fn(ClientConsoleValue) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send>;

    /// Enqueue one microtask; events are never delivered synchronously inside hooks.
    fn queue_microtask(&self, task: Box<dyn FnOnce() + Send>);

    /// Monotonic millisecond clock of the realm (`Date.now`).
    fn now_ms(&self) -> f64;
}

/// `(browser method name, wire console type)` in declaration order.
pub const METHODS: &[(&str, RuntimeConsoleType)] = &[
    ("log", RuntimeConsoleType::Log),
    ("debug", RuntimeConsoleType::Debug),
    ("info", RuntimeConsoleType::Info),
    ("error", RuntimeConsoleType::Error),
    ("warn", RuntimeConsoleType::Warning),
    ("dir", RuntimeConsoleType::Dir),
    ("dirxml", RuntimeConsoleType::Dirxml),
    ("table", RuntimeConsoleType::Table),
    ("trace", RuntimeConsoleType::Trace),
    ("clear", RuntimeConsoleType::Clear),
    ("group", RuntimeConsoleType::StartGroup),
    ("groupCollapsed", RuntimeConsoleType::StartGroupCollapsed),
    ("groupEnd", RuntimeConsoleType::EndGroup),
    ("assert", RuntimeConsoleType::Assert),
    ("profile", RuntimeConsoleType::Profile),
    ("profileEnd", RuntimeConsoleType::ProfileEnd),
    ("count", RuntimeConsoleType::Count),
    ("timeEnd", RuntimeConsoleType::TimeEnd),
];

/// Browser console method names interceptable by the observer.
pub type ConsoleMethodName = &'static str;

struct InstalledMethod {
    name: ConsoleMethodName,
    disposer: Box<dyn FnOnce() + Send>,
}

struct SharedObserverState {
    sessions: Mutex<HashSet<ClientRuntimeSessionId>>,
    active: Mutex<bool>,
    closed: Mutex<bool>,
}

/// Installs one transparent console/error observer and fans out session-local values.
pub struct ClientConsoleObserver {
    runtime: Arc<dyn ClientConsoleRuntime>,
    sink: ClientConsoleSink,
    platform: Arc<dyn ClientConsolePlatform>,
    state: Arc<SharedObserverState>,
    installed: Vec<InstalledMethod>,
    global_disposers: Vec<Box<dyn FnOnce() + Send>>,
}

impl ClientConsoleObserver {
    pub fn new(
        runtime: Arc<dyn ClientConsoleRuntime>,
        sink: ClientConsoleSink,
        platform: Arc<dyn ClientConsolePlatform>,
    ) -> Self {
        Self {
            runtime,
            sink,
            platform,
            state: Arc::new(SharedObserverState {
                sessions: Mutex::new(HashSet::new()),
                active: Mutex::new(false),
                closed: Mutex::new(false),
            }),
            installed: Vec::new(),
            global_disposers: Vec::new(),
        }
    }

    /// Start producing events for one DevTools Runtime session.
    pub fn enable(&mut self, session_id: ClientRuntimeSessionId) {
        if *self.state.closed.lock().expect("observer lock poisoned") {
            return;
        }
        self.state
            .sessions
            .lock()
            .expect("observer lock poisoned")
            .insert(session_id);
        if !*self.state.active.lock().expect("observer lock poisoned") {
            self.install();
        }
    }

    /// Stop producing events and release Console objects for one session.
    pub fn disable(&mut self, session_id: &ClientRuntimeSessionId) {
        self.state
            .sessions
            .lock()
            .expect("observer lock poisoned")
            .remove(session_id);
        self.runtime.release_object_group(session_id, "console");
        if self
            .state
            .sessions
            .lock()
            .expect("observer lock poisoned")
            .is_empty()
        {
            self.uninstall();
        }
    }

    /// Restore original browser hooks and clear every active session.
    pub fn close(&mut self) {
        let mut closed = self.state.closed.lock().expect("observer lock poisoned");
        if *closed {
            return;
        }
        *closed = true;
        drop(closed);
        self.reset();
    }

    /// Stop observing the current source generation while allowing a later reconnect.
    pub fn reset(&mut self) {
        self.state
            .sessions
            .lock()
            .expect("observer lock poisoned")
            .clear();
        self.uninstall();
    }

    /// Whether console hooks are currently installed.
    pub fn is_active(&self) -> bool {
        *self.state.active.lock().expect("observer lock poisoned")
    }

    /// Deliver one console-method invocation captured by the realm hooks.
    ///
    /// `asserted` mirrors the `console.assert` special case: the first argument is
    /// the assertion condition, and events are produced only when it is falsy.
    pub fn capture_console_call(
        &self,
        method: &str,
        kind: RuntimeConsoleType,
        args: Vec<ClientConsoleValue>,
    ) {
        let values = if method == "assert" {
            let condition_truthy = args.first().is_some_and(|value| {
                matches!(
                    &value.0,
                    dsh_prelude::serde_json::Value::Bool(true)
                        | dsh_prelude::serde_json::Value::Number(_)
                        | dsh_prelude::serde_json::Value::String(_)
                )
            });
            if condition_truthy {
                return;
            }
            args.into_iter().skip(1).collect()
        } else {
            args
        };
        let timestamp = self.platform.now_ms();
        capture_console_impl(
            &self.state,
            &self.runtime,
            &self.sink,
            &self.platform,
            kind,
            values,
            timestamp,
        );
    }

    /// Deliver one uncaught error or unhandled rejection captured by global hooks.
    pub fn capture_exception(&self, error: ClientConsoleValue) {
        let timestamp = self.platform.now_ms();
        capture_exception_impl(
            &self.state,
            &self.runtime,
            &self.sink,
            &self.platform,
            error,
            timestamp,
        );
    }

    fn install(&mut self) {
        *self.state.active.lock().expect("observer lock poisoned") = true;
        // Method wrappers route directly into the fan-out logic through shared state;
        // `assert` argument trimming happens in capture.
        for (name, kind) in METHODS {
            let kind = *kind;
            let name_static: &'static str = name;
            let state = Arc::clone(&self.state);
            let runtime = Arc::clone(&self.runtime);
            let sink = Arc::clone(&self.sink);
            let platform = Arc::clone(&self.platform);
            let wrapper = Box::new(move |args: Vec<ClientConsoleValue>| {
                let values = if name_static == "assert" {
                    let condition_truthy = args.first().is_some_and(|value| {
                        matches!(
                            &value.0,
                            dsh_prelude::serde_json::Value::Bool(true)
                                | dsh_prelude::serde_json::Value::Number(_)
                                | dsh_prelude::serde_json::Value::String(_)
                        )
                    });
                    if condition_truthy {
                        return;
                    }
                    args.into_iter().skip(1).collect::<Vec<_>>()
                } else {
                    args
                };
                let timestamp = platform.now_ms();
                capture_console_impl(&state, &runtime, &sink, &platform, kind, values, timestamp);
            });
            if let Some(disposer) = self.platform.hook_method(name, wrapper) {
                self.installed.push(InstalledMethod { name, disposer });
            }
        }
        let error_state = Arc::clone(&self.state);
        let error_runtime = Arc::clone(&self.runtime);
        let error_sink = Arc::clone(&self.sink);
        let error_platform = Arc::clone(&self.platform);
        self.global_disposers
            .push(self.platform.on_error(Box::new(move |error| {
                let timestamp = error_platform.now_ms();
                capture_exception_impl(
                    &error_state,
                    &error_runtime,
                    &error_sink,
                    &error_platform,
                    error,
                    timestamp,
                );
            })));
        let rejection_state = Arc::clone(&self.state);
        let rejection_runtime = Arc::clone(&self.runtime);
        let rejection_sink = Arc::clone(&self.sink);
        let rejection_platform = Arc::clone(&self.platform);
        self.global_disposers.push(
            self.platform
                .on_unhandled_rejection(Box::new(move |reason| {
                    let timestamp = rejection_platform.now_ms();
                    capture_exception_impl(
                        &rejection_state,
                        &rejection_runtime,
                        &rejection_sink,
                        &rejection_platform,
                        reason,
                        timestamp,
                    );
                })),
        );
    }

    fn uninstall(&mut self) {
        {
            let mut active = self.state.active.lock().expect("observer lock poisoned");
            if !*active {
                return;
            }
            *active = false;
        }
        for disposer in self.global_disposers.drain(..).rev() {
            disposer();
        }
        // Restore console methods in reverse installation order.
        for method in self.installed.drain(..).rev() {
            let _restored = method.name;
            (method.disposer)();
        }
    }
}

fn capture_console_impl(
    state: &Arc<SharedObserverState>,
    runtime: &Arc<dyn ClientConsoleRuntime>,
    sink: &ClientConsoleSink,
    platform: &Arc<dyn ClientConsolePlatform>,
    kind: RuntimeConsoleType,
    values: Vec<ClientConsoleValue>,
    timestamp: f64,
) {
    // Stack capture is owned by the realm executor inside console_event; the
    // observer only sequences microtask delivery per session.
    let sessions: Vec<ClientRuntimeSessionId> = state
        .sessions
        .lock()
        .expect("observer lock poisoned")
        .iter()
        .cloned()
        .collect();
    let runtime = Arc::clone(runtime);
    let sink = Arc::clone(sink);
    platform.queue_microtask(Box::new(move || {
        for session_id in sessions {
            let event = runtime.console_event(&session_id, kind, &values, timestamp, None);
            // Console observation must not affect the page's original console call.
            if let Ok(event) = event {
                sink(&session_id, &event);
            }
        }
    }));
}

fn capture_exception_impl(
    state: &Arc<SharedObserverState>,
    runtime: &Arc<dyn ClientConsoleRuntime>,
    sink: &ClientConsoleSink,
    platform: &Arc<dyn ClientConsolePlatform>,
    error: ClientConsoleValue,
    timestamp: f64,
) {
    let sessions: Vec<ClientRuntimeSessionId> = state
        .sessions
        .lock()
        .expect("observer lock poisoned")
        .iter()
        .cloned()
        .collect();
    let runtime = Arc::clone(runtime);
    let sink = Arc::clone(sink);
    platform.queue_microtask(Box::new(move || {
        for session_id in sessions {
            // Exception observation must not affect browser error dispatch.
            if let Ok(event) = runtime.exception_event(&session_id, &error, timestamp, None) {
                sink(&session_id, &event);
            }
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    use std::sync::Mutex as StdMutex;

    struct MockRuntime {
        released: StdMutex<Vec<(String, String)>>,
    }

    impl ClientConsoleRuntime for MockRuntime {
        fn release_object_group(&self, session_id: &ClientRuntimeSessionId, group: &str) {
            self.released
                .lock()
                .unwrap()
                .push((session_id.to_string(), group.to_owned()));
        }

        fn console_event(
            &self,
            _session_id: &ClientRuntimeSessionId,
            kind: RuntimeConsoleType,
            _arguments: &[ClientConsoleValue],
            timestamp: f64,
            _stack_trace: Option<crate::units::u046a::cdp::RuntimeStackTrace>,
        ) -> Result<ClientConsoleBackendEvent, String> {
            Ok(ClientConsoleBackendEvent::ConsoleApi {
                event: crate::units::u046a::cdp::RuntimeConsoleEvent {
                    kind,
                    arguments: vec![],
                    timestamp,
                    context_id: None,
                    stack_trace: None,
                },
            })
        }

        fn exception_event(
            &self,
            _session_id: &ClientRuntimeSessionId,
            _error: &ClientConsoleValue,
            timestamp: f64,
            _stack_trace: Option<crate::units::u046a::cdp::RuntimeStackTrace>,
        ) -> Result<ClientConsoleBackendEvent, String> {
            Ok(ClientConsoleBackendEvent::Exception {
                event: crate::units::u047a::console_frames::ClientRuntimeExceptionEvent {
                    timestamp,
                    context_id: None,
                    details: crate::units::u046a::cdp::ClientRuntimeExceptionDetails {
                        text: "boom".to_owned(),
                        line_number: 0,
                        column_number: 0,
                        url: None,
                        stack_trace: None,
                        exception: None,
                    },
                },
            })
        }
    }

    struct MockPlatform {
        microtasks: StdMutex<Vec<Box<dyn FnOnce() + Send>>>,
    }

    impl ClientConsolePlatform for MockPlatform {
        fn hook_method(
            &self,
            _name: &str,
            _wrapper: Box<dyn Fn(Vec<ClientConsoleValue>) + Send + Sync>,
        ) -> Option<Box<dyn FnOnce() + Send>> {
            Some(Box::new(|| {}))
        }

        fn on_error(
            &self,
            _listener: Box<dyn Fn(ClientConsoleValue) + Send + Sync>,
        ) -> Box<dyn FnOnce() + Send> {
            Box::new(|| {})
        }

        fn on_unhandled_rejection(
            &self,
            _listener: Box<dyn Fn(ClientConsoleValue) + Send + Sync>,
        ) -> Box<dyn FnOnce() + Send> {
            Box::new(|| {})
        }

        fn queue_microtask(&self, task: Box<dyn FnOnce() + Send>) {
            self.microtasks.lock().unwrap().push(task);
        }

        fn now_ms(&self) -> f64 {
            100.0
        }
    }

    fn session(text: &str) -> ClientRuntimeSessionId {
        ClientRuntimeSessionId::new(text).unwrap()
    }

    #[test]
    fn method_table_matches_wire_console_types() {
        assert_eq!(METHODS.len(), 18);
        assert_eq!(METHODS[4], ("warn", RuntimeConsoleType::Warning));
        assert_eq!(METHODS[10], ("group", RuntimeConsoleType::StartGroup));
    }

    #[test]
    fn enable_installs_hooks_once_and_disable_releases_console_group() {
        let runtime = Arc::new(MockRuntime {
            released: StdMutex::new(Vec::new()),
        });
        let platform = Arc::new(MockPlatform {
            microtasks: StdMutex::new(Vec::new()),
        });
        let sink: ClientConsoleSink = Arc::new(|_, _| {});
        let mut observer = ClientConsoleObserver::new(runtime.clone(), sink, platform);
        observer.enable(session("s1"));
        assert!(observer.is_active());
        observer.enable(session("s2"));
        observer.disable(&session("s1"));
        assert_eq!(runtime.released.lock().unwrap().len(), 1);
        // One session remains: hooks stay installed.
        assert!(observer.is_active());
        observer.disable(&session("s2"));
        assert!(!observer.is_active());
    }

    #[test]
    fn console_capture_fans_out_to_every_session_in_a_microtask() {
        let runtime = Arc::new(MockRuntime {
            released: StdMutex::new(Vec::new()),
        });
        let platform = Arc::new(MockPlatform {
            microtasks: StdMutex::new(Vec::new()),
        });
        let events = Arc::new(StdMutex::new(Vec::new()));
        let collected = Arc::clone(&events);
        let sink: ClientConsoleSink = Arc::new(move |session, event| {
            collected
                .lock()
                .unwrap()
                .push((session.to_string(), event.clone()));
        });
        let mut observer = ClientConsoleObserver::new(runtime, sink, platform.clone());
        observer.enable(session("s1"));
        observer.enable(session("s2"));
        observer.capture_console_call(
            "log",
            RuntimeConsoleType::Log,
            vec![ClientConsoleValue(json!(1))],
        );
        // Delivery is never synchronous.
        assert!(events.lock().unwrap().is_empty());
        let tasks: Vec<Box<dyn FnOnce() + Send>> =
            platform.microtasks.lock().unwrap().drain(..).collect();
        for task in tasks {
            task();
        }
        assert_eq!(events.lock().unwrap().len(), 2);
    }

    #[test]
    fn assert_with_truthy_condition_produces_no_event() {
        let runtime = Arc::new(MockRuntime {
            released: StdMutex::new(Vec::new()),
        });
        let platform = Arc::new(MockPlatform {
            microtasks: StdMutex::new(Vec::new()),
        });
        let sink: ClientConsoleSink = Arc::new(|_, _| {});
        let mut observer = ClientConsoleObserver::new(runtime, sink, platform.clone());
        observer.enable(session("s1"));
        observer.capture_console_call(
            "assert",
            RuntimeConsoleType::Assert,
            vec![
                ClientConsoleValue(json!(true)),
                ClientConsoleValue(json!("hidden")),
            ],
        );
        assert!(platform.microtasks.lock().unwrap().is_empty());
        observer.capture_console_call(
            "assert",
            RuntimeConsoleType::Assert,
            vec![
                ClientConsoleValue(json!(false)),
                ClientConsoleValue(json!("shown")),
            ],
        );
        assert_eq!(platform.microtasks.lock().unwrap().len(), 1);
    }

    #[test]
    fn exception_capture_reaches_sessions() {
        let runtime = Arc::new(MockRuntime {
            released: StdMutex::new(Vec::new()),
        });
        let platform = Arc::new(MockPlatform {
            microtasks: StdMutex::new(Vec::new()),
        });
        let events = Arc::new(StdMutex::new(Vec::new()));
        let collected = Arc::clone(&events);
        let sink: ClientConsoleSink = Arc::new(move |session, _event| {
            collected.lock().unwrap().push(session.to_string());
        });
        let mut observer = ClientConsoleObserver::new(runtime, sink, platform.clone());
        observer.enable(session("s1"));
        observer.capture_exception(ClientConsoleValue(json!("failure")));
        let tasks: Vec<Box<dyn FnOnce() + Send>> =
            platform.microtasks.lock().unwrap().drain(..).collect();
        for task in tasks {
            task();
        }
        assert_eq!(events.lock().unwrap().len(), 1);
    }

    #[test]
    fn close_is_idempotent_and_blocks_later_enable() {
        let runtime = Arc::new(MockRuntime {
            released: StdMutex::new(Vec::new()),
        });
        let platform = Arc::new(MockPlatform {
            microtasks: StdMutex::new(Vec::new()),
        });
        let sink: ClientConsoleSink = Arc::new(|_, _| {});
        let mut observer = ClientConsoleObserver::new(runtime, sink, platform);
        observer.enable(session("s1"));
        observer.close();
        observer.close();
        assert!(!observer.is_active());
        observer.enable(session("s2"));
        assert!(!observer.is_active());
    }
}
