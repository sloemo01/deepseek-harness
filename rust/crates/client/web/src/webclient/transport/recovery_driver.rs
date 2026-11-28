//! WASM driver around the pure effect-driven connection recovery controller.
//!
//! The controller owns backoff policy and generation state. This module supplies
//! browser time, jitter, online/offline events, readiness deadline timers, and
//! per-generation `AbortController` cancellation without importing Tokio.

#[cfg(target_arch = "wasm32")]
mod browser {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    use dsh_client_connection::units::u139a::recovery::{
        Cancellation, Controller, Effect, GenerationId, HostInfo, Timing,
    };
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{AbortController, AbortSignal, Event};

    /// Sink for controller effects. A start effect carries that generation's
    /// browser abort signal; all other effects carry `None`.
    pub type RecoveryEffectSink = Rc<dyn Fn(Effect, Option<AbortSignal>)>;

    /// Current browser monotonic clock in milliseconds.
    pub fn monotonic_now_ms() -> u64 {
        web_sys::window()
            .and_then(|window| window.performance())
            .map(|performance| performance.now().max(0.0) as u64)
            .unwrap_or(0)
    }

    /// Random unit interval for backoff jitter. Jitter is not a security value.
    pub fn jitter() -> f64 {
        js_sys::Math::random().clamp(0.0, 1.0)
    }

    /// Promise-backed browser sleep used by transport owners that need a local timer.
    pub async fn sleep_ms(milliseconds: u32) {
        let promise = js_sys::Promise::new(&mut |resolve, _| {
            if let Some(window) = web_sys::window() {
                let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                    resolve.unchecked_ref(),
                    milliseconds as i32,
                );
            } else {
                let _ = resolve.call0(&wasm_bindgen::JsValue::UNDEFINED);
            }
        });
        let _ = JsFuture::from(promise).await;
    }

    struct Inner {
        controller: Controller,
        sink: RecoveryEffectSink,
        aborts: HashMap<u64, AbortController>,
        timer_id: Option<i32>,
        timer_closure: Option<Closure<dyn FnMut()>>,
        online_closure: Option<Closure<dyn FnMut(Event)>>,
        offline_closure: Option<Closure<dyn FnMut(Event)>>,
        disposed: bool,
    }

    /// Browser execution driver for the shared pure recovery controller.
    ///
    /// Replacement remains quiescent: the controller emits `Cancel`, and only the
    /// owner's later `generation_ended` observation allows the next generation.
    #[derive(Clone)]
    pub struct BrowserRecoveryDriver {
        inner: Rc<RefCell<Inner>>,
    }

    impl BrowserRecoveryDriver {
        /// Construct and install online/offline listeners.
        pub fn new(timing: Timing, sink: RecoveryEffectSink) -> Result<Self, String> {
            let controller = Controller::new(timing).map_err(str::to_owned)?;
            let inner = Rc::new(RefCell::new(Inner {
                controller,
                sink,
                aborts: HashMap::new(),
                timer_id: None,
                timer_closure: None,
                online_closure: None,
                offline_closure: None,
                disposed: false,
            }));
            let window =
                web_sys::window().ok_or_else(|| "browser window is unavailable".to_owned())?;

            let timer_weak = Rc::downgrade(&inner);
            let timer = Closure::<dyn FnMut()>::new(move || {
                let Some(inner) = timer_weak.upgrade() else {
                    return;
                };
                {
                    let mut borrowed = inner.borrow_mut();
                    if borrowed.disposed {
                        return;
                    }
                    borrowed.timer_id = None;
                }
                let effects = inner.borrow_mut().controller.tick(monotonic_now_ms());
                Self::dispatch(&inner, effects);
            });
            inner.borrow_mut().timer_closure = Some(timer);

            let online_weak = Rc::downgrade(&inner);
            let online = Closure::<dyn FnMut(Event)>::new(move |_event| {
                if let Some(inner) = online_weak.upgrade() {
                    Self::network_available_inner(&inner, true);
                }
            });
            window
                .add_event_listener_with_callback("online", online.as_ref().unchecked_ref())
                .map_err(|error| format!("online listener failed: {error:?}"))?;

            let offline_weak = Rc::downgrade(&inner);
            let offline = Closure::<dyn FnMut(Event)>::new(move |_event| {
                if let Some(inner) = offline_weak.upgrade() {
                    Self::network_available_inner(&inner, false);
                }
            });
            window
                .add_event_listener_with_callback("offline", offline.as_ref().unchecked_ref())
                .map_err(|error| format!("offline listener failed: {error:?}"))?;

            {
                let mut borrowed = inner.borrow_mut();
                borrowed.online_closure = Some(online);
                borrowed.offline_closure = Some(offline);
            }
            Ok(Self { inner })
        }

        /// Whether the browser currently believes the network is online.
        pub fn online() -> bool {
            web_sys::window().is_none_or(|window| window.navigator().on_line())
        }

        /// Start automatic connection management.
        pub fn start(&self) {
            let effects = self.inner.borrow_mut().controller.start(monotonic_now_ms());
            Self::dispatch(&self.inner, effects);
        }

        /// Stop management and cancel the active generation, if any.
        pub fn stop(&self) {
            let effects = self.inner.borrow_mut().controller.stop();
            Self::dispatch(&self.inner, effects);
        }

        /// Request immediate replacement. If a generation is active, replacement
        /// is deferred until the owner reports its quiescence through `generation_ended`.
        pub fn reconnect(&self) {
            let effects = self
                .inner
                .borrow_mut()
                .controller
                .reconnect(monotonic_now_ms());
            Self::dispatch(&self.inner, effects);
        }

        /// Report one generation ready before its deadline.
        pub fn generation_ready(&self, id: GenerationId, host: HostInfo) {
            let effects = self
                .inner
                .borrow_mut()
                .controller
                .ready(id, host, monotonic_now_ms());
            Self::dispatch(&self.inner, effects);
        }

        /// Report one generation quiescent after cancellation or loss.
        pub fn generation_ended(&self, id: GenerationId) {
            let jitter = jitter();
            let effects = self
                .inner
                .borrow_mut()
                .controller
                .ended(id, monotonic_now_ms(), jitter);
            self.inner.borrow_mut().aborts.remove(&id.as_u64());
            Self::dispatch(&self.inner, effects);
        }

        /// Signal owned by one active generation.
        pub fn generation_signal(&self, id: GenerationId) -> Option<AbortSignal> {
            self.inner
                .borrow()
                .aborts
                .get(&id.as_u64())
                .map(AbortController::signal)
        }

        /// The next controller deadline on the browser monotonic clock.
        pub fn deadline(&self) -> Option<u64> {
            self.inner.borrow().controller.deadline()
        }

        fn network_available_inner(inner: &Rc<RefCell<Inner>>, online: bool) {
            let jitter = jitter();
            let effects =
                inner
                    .borrow_mut()
                    .controller
                    .network_available(online, monotonic_now_ms(), jitter);
            Self::dispatch(inner, effects);
        }

        fn dispatch(inner: &Rc<RefCell<Inner>>, effects: Vec<Effect>) {
            if effects.is_empty() {
                Self::schedule_deadline(inner);
                return;
            }
            let (sink, prepared) = {
                let mut borrowed = inner.borrow_mut();
                let sink = borrowed.sink.clone();
                let prepared = effects
                    .into_iter()
                    .map(|effect| {
                        let signal = match &effect {
                            Effect::Start { id, .. } => {
                                let controller = AbortController::new().ok();
                                if let Some(controller) = controller {
                                    let signal = controller.signal();
                                    borrowed.aborts.insert(id.as_u64(), controller);
                                    Some(signal)
                                } else {
                                    None
                                }
                            }
                            Effect::Cancel { id, .. } => {
                                if let Some(controller) = borrowed.aborts.remove(&id.as_u64()) {
                                    controller.abort();
                                }
                                None
                            }
                            _ => None,
                        };
                        (effect, signal)
                    })
                    .collect::<Vec<_>>();
                (sink, prepared)
            };
            for (effect, signal) in prepared {
                sink(effect, signal);
            }
            Self::schedule_deadline(inner);
        }

        fn schedule_deadline(inner: &Rc<RefCell<Inner>>) {
            let Some(window) = web_sys::window() else {
                return;
            };
            let now = monotonic_now_ms();
            let (deadline, old_timer) = {
                let mut borrowed = inner.borrow_mut();
                let old_timer = borrowed.timer_id.take();
                (borrowed.controller.deadline(), old_timer)
            };
            if let Some(old_timer) = old_timer {
                window.clear_timeout_with_handle(old_timer);
            }
            let Some(deadline) = deadline else {
                return;
            };
            let delay = deadline.saturating_sub(now).min(i32::MAX as u64) as i32;
            let callback = {
                let borrowed = inner.borrow();
                borrowed
                    .timer_closure
                    .as_ref()
                    .map(|closure| closure.as_ref().unchecked_ref::<js_sys::Function>().clone())
            };
            let Some(callback) = callback else {
                return;
            };
            if let Ok(timer_id) =
                window.set_timeout_with_callback_and_timeout_and_arguments_0(&callback, delay)
            {
                inner.borrow_mut().timer_id = Some(timer_id);
            }
        }

        /// Remove listeners and cancel timers. The page is the process owner, so
        /// this is deterministic cleanup rather than reliance on wasm linear-memory drop.
        pub fn dispose(&self) {
            let (timer, online, offline) = {
                let mut borrowed = self.inner.borrow_mut();
                borrowed.disposed = true;
                (
                    borrowed.timer_id.take(),
                    borrowed.online_closure.take(),
                    borrowed.offline_closure.take(),
                )
            };
            if let Some(window) = web_sys::window() {
                if let Some(timer) = timer {
                    window.clear_timeout_with_handle(timer);
                }
                if let Some(online) = online {
                    let _ = window.remove_event_listener_with_callback(
                        "online",
                        online.as_ref().unchecked_ref(),
                    );
                }
                if let Some(offline) = offline {
                    let _ = window.remove_event_listener_with_callback(
                        "offline",
                        offline.as_ref().unchecked_ref(),
                    );
                }
            }
            self.inner.borrow_mut().timer_closure = None;
        }
    }

    impl Drop for BrowserRecoveryDriver {
        fn drop(&mut self) {
            if Rc::strong_count(&self.inner) == 1 {
                self.dispose();
            }
        }
    }

    /// Cancellation reasons re-exported for browser composition code.
    pub type BrowserCancellation = Cancellation;
}

#[cfg(target_arch = "wasm32")]
pub use browser::{
    BrowserCancellation, BrowserRecoveryDriver, RecoveryEffectSink, jitter, monotonic_now_ms,
    sleep_ms,
};
