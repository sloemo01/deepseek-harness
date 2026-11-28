//! Connection generation readiness, cancellation, and continuous recovery.

use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Duration;

use tokio::sync::oneshot;

use crate::units::u139a::{ConnectionHostInfo, ConnectionRecoveryConfig, ConnectionState};

use super::signal::ClientAbortSignal;

pub const MANUAL_RECONNECT: &str = "connection: manual reconnect requested";
pub const NETWORK_STATE_CHANGED: &str = "connection: browser network state changed";

/// Validate complete recovery timing with the browser parser's explicit finite-factor error.
pub fn validate_connection_recovery(
    config: ConnectionRecoveryConfig,
) -> Result<ConnectionRecoveryConfig, String> {
    if !config.backoff_factor.is_finite() {
        return Err("connection recovery backoffFactor must be finite".to_owned());
    }
    config.validate()
}

/// One successfully established Host generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionGeneration {
    /// Monotone generation number within this Client runtime.
    pub id: u64,
    /// Host facts carried by this generation's opening frame.
    pub host: ConnectionHostInfo,
}

#[derive(Default)]
pub struct ConnectionSinks {
    pub on_connected: Option<Box<dyn Fn(ConnectionHostInfo) + Send + Sync>>,
    pub on_state_change: Option<Box<dyn Fn(ConnectionState) + Send + Sync>>,
    pub on_reconnect_requested: Option<Box<dyn Fn() + Send + Sync>>,
}

impl ConnectionSinks {
    pub fn new() -> Self {
        Self::default()
    }
}

pub type ConnectionFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
pub type ConnectionGenerationResult = Result<(), String>;

/// One long-lived source defining a Connection generation. It must call the
/// ready reporter only after incremental listeners are attached, then remain
/// pending until generation loss or cancellation.
pub type ConnectionGenerationSource = Arc<
    dyn Fn(ClientAbortSignal, ReadyReporter) -> ConnectionFuture<ConnectionGenerationResult>
        + Send
        + Sync,
>;

/// One-shot readiness reporter passed to a generation source. Repeat and stale
/// reports are ignored exactly as in the browser controller.
#[derive(Clone)]
pub struct ReadyReporter(Arc<dyn Fn(ConnectionHostInfo) + Send + Sync>);

impl ReadyReporter {
    pub fn report(&self, host: ConnectionHostInfo) {
        (self.0)(host)
    }
}

/// Interruptible sleep used by the retry loop. The return value is whether the
/// full delay elapsed rather than cancellation winning first.
pub async fn sleep(ms: u64, signal: ClientAbortSignal) -> bool {
    if signal.is_aborted() {
        return false;
    }
    tokio::select! {
        () = tokio::time::sleep(Duration::from_millis(ms)) => true,
        () = signal.aborted() => false,
    }
}

pub async fn wait_for_abort(signal: ClientAbortSignal) {
    signal.aborted().await
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic".to_owned()
    }
}

fn call_sink(fn_: impl FnOnce()) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(fn_)) {
        tracing::error!(
            "[connection] connection sink threw: {}",
            panic_message(&*payload)
        );
    }
}

/// Report a slow handshake before the hard deadline ends its generation.
pub async fn wait_for_ready(
    mut ready: oneshot::Receiver<ConnectionHostInfo>,
    config: ConnectionRecoveryConfig,
    signal: ClientAbortSignal,
) -> Result<ConnectionHostInfo, String> {
    let warning = tokio::time::sleep(Duration::from_millis(config.generation_ready_warn_ms));
    tokio::pin!(warning);
    let timeout = tokio::time::sleep(Duration::from_millis(config.generation_ready_timeout_ms));
    tokio::pin!(timeout);
    let mut warned = false;
    loop {
        tokio::select! {
            value = &mut ready => {
                return value.map_err(|_| "connection generation ended".to_owned());
            }
            () = &mut warning, if !warned => {
                warned = true;
                tracing::warn!(
                    "[connection] generation is still not ready after {}ms",
                    config.generation_ready_warn_ms
                );
            }
            () = &mut timeout => {
                let message = format!(
                    "connection generation was not ready within {}ms",
                    config.generation_ready_timeout_ms
                );
                tracing::warn!("[connection] {message}; cancelling generation");
                return Err(message);
            }
            () = signal.aborted() => {
                return Err(match signal.reason() {
                    Some(reason) => format!("connection generation aborted: {reason}"),
                    None => "connection generation aborted".to_owned(),
                });
            }
        }
    }
}

/// Opens the registered generation source, reconnecting with exponential
/// backoff on loss. Sink panics are isolated from the pump.
pub struct ConnectionController {
    source: ConnectionGenerationSource,
    sinks: Arc<ConnectionSinks>,
    config: ConnectionRecoveryConfig,
    generation: AtomicU64,
    attempt: AtomicU64,
    current: Mutex<Option<ClientAbortSignal>>,
    retry_delay: Mutex<Option<ClientAbortSignal>>,
    running: AtomicBool,
    immediate_retry: AtomicBool,
    network_available: AtomicBool,
    last_state: Mutex<Option<ConnectionState>>,
}

impl ConnectionController {
    pub fn new(
        source: ConnectionGenerationSource,
        sinks: ConnectionSinks,
        config: ConnectionRecoveryConfig,
    ) -> Result<Arc<Self>, String> {
        Ok(Arc::new(Self {
            source,
            sinks: Arc::new(sinks),
            config: validate_connection_recovery(config)?,
            generation: AtomicU64::new(0),
            attempt: AtomicU64::new(0),
            current: Mutex::new(None),
            retry_delay: Mutex::new(None),
            running: AtomicBool::new(false),
            immediate_retry: AtomicBool::new(false),
            network_available: AtomicBool::new(true),
            last_state: Mutex::new(None),
        }))
    }

    /// Idempotently begin the connect/pump/reconnect loop.
    pub fn start(self: &Arc<Self>) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let controller = Arc::clone(self);
        tokio::spawn(async move { controller.loop_body().await });
    }

    /// Stop the loop and abort the current generation source.
    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(current) = self
            .current
            .lock()
            .expect("current generation poisoned")
            .take()
        {
            current.abort(None);
        }
        if let Some(retry) = self
            .retry_delay
            .lock()
            .expect("retry delay poisoned")
            .take()
        {
            retry.abort(None);
        }
    }

    /// Reset retry progression and replace the current generation or retry delay immediately.
    pub fn reconnect(&self) {
        if !self.running.load(Ordering::SeqCst) {
            return;
        }
        self.attempt.store(0, Ordering::SeqCst);
        self.immediate_retry.store(true, Ordering::SeqCst);
        self.emit_state(ConnectionState::Connecting);
        if !self.running.load(Ordering::SeqCst) {
            return;
        }
        if let Some(current) = self
            .current
            .lock()
            .expect("current generation poisoned")
            .clone()
        {
            current.abort(Some(MANUAL_RECONNECT.to_owned()));
        }
        if let Some(retry) = self
            .retry_delay
            .lock()
            .expect("retry delay poisoned")
            .clone()
        {
            retry.abort(Some(MANUAL_RECONNECT.to_owned()));
        }
    }

    /// Suspend automatic retries while offline and restart backoff when the network returns.
    pub fn set_network_available(&self, available: bool) {
        if self.network_available.swap(available, Ordering::SeqCst) == available {
            return;
        }
        self.attempt.store(0, Ordering::SeqCst);
        self.immediate_retry.store(false, Ordering::SeqCst);
        if !self.running.load(Ordering::SeqCst) {
            return;
        }
        self.emit_state(if available {
            ConnectionState::Connecting
        } else {
            ConnectionState::Disconnected
        });
        if !self.running.load(Ordering::SeqCst) {
            return;
        }
        if let Some(current) = self
            .current
            .lock()
            .expect("current generation poisoned")
            .clone()
        {
            current.abort(Some(NETWORK_STATE_CHANGED.to_owned()));
        }
        if let Some(retry) = self
            .retry_delay
            .lock()
            .expect("retry delay poisoned")
            .clone()
        {
            retry.abort(Some(NETWORK_STATE_CHANGED.to_owned()));
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn backoff_cap(&self, attempt: u64) -> u64 {
        let exponent = attempt.saturating_sub(1).min(i32::MAX as u64) as i32;
        (self.config.backoff_base_ms as f64 * self.config.backoff_factor.powi(exponent))
            .min(self.config.backoff_max_ms as f64) as u64
    }

    fn backoff_delay(&self, attempt: u64) -> Duration {
        let cap = self.backoff_cap(attempt) as f64;
        Duration::from_millis((cap / 2.0 + rand::random::<f64>() * (cap / 2.0)) as u64)
    }

    fn is_retry_interrupted(&self, immediate: bool) -> bool {
        self.immediate_retry.load(Ordering::SeqCst)
            || (!self.network_available.load(Ordering::SeqCst) && !immediate)
    }

    fn is_generation_active(&self, signal: &ClientAbortSignal) -> bool {
        self.is_running() && !signal.is_aborted()
    }

    fn replace_current(&self, signal: &ClientAbortSignal) {
        *self.current.lock().expect("current generation poisoned") = Some(signal.clone());
    }

    fn clear_current(&self, signal: &ClientAbortSignal) {
        let mut current = self.current.lock().expect("current generation poisoned");
        if current.as_ref().is_some_and(|active| active.same(signal)) {
            *current = None;
        }
    }

    fn replace_retry_delay(&self, signal: &ClientAbortSignal) {
        *self.retry_delay.lock().expect("retry delay poisoned") = Some(signal.clone());
    }

    fn clear_retry_delay(&self, signal: &ClientAbortSignal) {
        let mut retry = self.retry_delay.lock().expect("retry delay poisoned");
        if retry.as_ref().is_some_and(|active| active.same(signal)) {
            *retry = None;
        }
    }

    async fn loop_body(self: Arc<Self>) {
        let mut retry = false;
        while self.is_running() {
            if !self.network_available.load(Ordering::SeqCst)
                && !self.immediate_retry.load(Ordering::SeqCst)
            {
                let retry_delay = ClientAbortSignal::new();
                self.replace_retry_delay(&retry_delay);
                self.emit_state(ConnectionState::Disconnected);
                retry_delay.aborted().await;
                self.clear_retry_delay(&retry_delay);
                if !self.is_running() {
                    return;
                }
                retry = true;
                continue;
            }

            let mut manual_attempt = false;
            if retry {
                let immediate = self.immediate_retry.swap(false, Ordering::SeqCst);
                if immediate {
                    self.attempt.store(0, Ordering::SeqCst);
                }
                manual_attempt = immediate;
                let attempt = self.attempt.fetch_add(1, Ordering::SeqCst) + 1;
                self.emit_state(ConnectionState::Connecting);
                if !self.is_running() {
                    return;
                }
                if self.is_retry_interrupted(immediate) {
                    continue;
                }
                if !immediate {
                    let retry_delay = ClientAbortSignal::new();
                    self.replace_retry_delay(&retry_delay);
                    let _ = sleep(
                        self.backoff_delay(attempt).as_millis() as u64,
                        retry_delay.clone(),
                    )
                    .await;
                    self.clear_retry_delay(&retry_delay);
                    if !self.is_running() {
                        return;
                    }
                    if retry_delay.is_aborted() {
                        continue;
                    }
                }
                tracing::warn!("[connection] connection lost, retry #{attempt}");
                if let Some(sink) = &self.sinks.on_reconnect_requested {
                    call_sink(|| sink());
                }
                if !self.is_running() {
                    return;
                }
            }

            let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
            let signal = ClientAbortSignal::new();
            self.replace_current(&signal);

            let source_ready = Arc::new(AtomicBool::new(false));
            let (ready_send, ready_receive) = oneshot::channel();
            let ready_send = Arc::new(Mutex::new(Some(ready_send)));
            let weak = Arc::downgrade(&self);
            let reporter_signal = signal.clone();
            let reporter_ready = Arc::clone(&source_ready);
            let reporter = ReadyReporter(Arc::new(move |host: ConnectionHostInfo| {
                let Some(controller) = Weak::upgrade(&weak) else {
                    return;
                };
                if reporter_ready.load(Ordering::SeqCst)
                    || generation != controller.generation.load(Ordering::SeqCst)
                    || !controller.is_generation_active(&reporter_signal)
                {
                    return;
                }
                reporter_ready.store(true, Ordering::SeqCst);
                if let Some(send) = ready_send.lock().expect("ready sender poisoned").take() {
                    let _ = send.send(host);
                }
            }));

            let source = Arc::clone(&self.source);
            let source_signal = signal.clone();
            let mut source_task = tokio::spawn(async move {
                let output = catch_unwind(AssertUnwindSafe(|| (source)(source_signal, reporter)));
                match output {
                    Ok(future) => future.await,
                    Err(_) => Err("connection generation failed".to_owned()),
                }
            });

            let readiness = wait_for_ready(ready_receive, self.config, signal.clone());
            tokio::pin!(readiness);
            let mut source_finished = false;
            let host = loop {
                tokio::select! {
                    joined = &mut source_task => {
                        source_finished = true;
                        let output = match joined {
                            Ok(output) => output,
                            Err(error) if error.is_panic() => Err("connection generation failed".to_owned()),
                            Err(_) => Err("connection generation ended".to_owned()),
                        };
                        break Err(match output {
                            Ok(()) => "connection generation ended".to_owned(),
                            Err(error) => error,
                        });
                    }
                    ready = &mut readiness => break ready,
                }
            };

            match host {
                Ok(host) => {
                    if !signal.is_aborted() {
                        self.attempt.store(0, Ordering::SeqCst);
                        self.emit_state(ConnectionState::Connected);
                        if self.is_generation_active(&signal) {
                            if let Some(sink) = &self.sinks.on_connected {
                                let host = host.clone();
                                call_sink(|| sink(host));
                            }
                        }
                    }
                }
                Err(error) => {
                    if !signal.is_aborted() {
                        signal.abort(Some(error));
                    }
                }
            }

            if !source_finished {
                // The generation source must settle after cancellation before a
                // replacement can start; the outcome itself has already been
                // represented by readiness/cancellation above.
                let _ = (&mut source_task).await;
            }
            self.clear_current(&signal);
            if !self.is_running() {
                return;
            }
            if manual_attempt {
                self.attempt.store(0, Ordering::SeqCst);
            }
            retry = true;
        }
    }

    /// Deduplicated state emission (sink isolation applies).
    fn emit_state(&self, state: ConnectionState) {
        {
            let mut last = self.last_state.lock().expect("connection state poisoned");
            if *last == Some(state) {
                return;
            }
            *last = Some(state);
        }
        if let Some(sink) = &self.sinks.on_state_change {
            call_sink(|| sink(state));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn fast() -> ConnectionRecoveryConfig {
        ConnectionRecoveryConfig {
            backoff_base_ms: 1,
            backoff_factor: 2.0,
            backoff_max_ms: 4,
            generation_ready_warn_ms: 5,
            generation_ready_timeout_ms: 50,
        }
    }

    #[test]
    fn random_ids_are_not_needed_for_controller_math() {
        let controller = ConnectionController::new(
            Arc::new(|_signal, _ready| Box::pin(async { Ok(()) })),
            ConnectionSinks::default(),
            fast(),
        )
        .unwrap();
        assert!(controller.backoff_delay(1).as_millis() <= 2);
    }

    #[tokio::test]
    async fn announces_ready_host_and_stops_generation() {
        let calls = Arc::new(AtomicUsize::new(0));
        let source_calls = Arc::clone(&calls);
        let source: ConnectionGenerationSource = Arc::new(move |signal, ready| {
            source_calls.fetch_add(1, Ordering::SeqCst);
            ready.report(ConnectionHostInfo { home: "/h".into() });
            Box::pin(async move {
                signal.aborted().await;
                Ok(())
            })
        });
        let connected = Arc::new(AtomicUsize::new(0));
        let connected_sink = Arc::clone(&connected);
        let controller = ConnectionController::new(
            source,
            ConnectionSinks {
                on_connected: Some(Box::new(move |host| {
                    assert_eq!(host.home, "/h");
                    connected_sink.fetch_add(1, Ordering::SeqCst);
                })),
                ..ConnectionSinks::default()
            },
            fast(),
        )
        .unwrap();
        controller.start();
        for _ in 0..100 {
            if connected.load(Ordering::SeqCst) == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert_eq!(connected.load(Ordering::SeqCst), 1);
        controller.stop();
    }
}
