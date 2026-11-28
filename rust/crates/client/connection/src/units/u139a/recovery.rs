use std::time::Duration;

/// Milliseconds on the embedding platform's monotonic clock. Browser and
/// native drivers own clock conversion so this controller remains wasm-safe.
pub type MonotonicMillis = u64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub backoff_base_ms: u32,
    pub backoff_factor: f64,
    pub backoff_max_ms: u32,
    pub ready_warn_ms: u32,
    pub ready_timeout_ms: u32,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            backoff_base_ms: 500,
            backoff_factor: 2.,
            backoff_max_ms: 10_000,
            ready_warn_ms: 3_000,
            ready_timeout_ms: 15_000,
        }
    }
}

impl Timing {
    fn valid(self) -> bool {
        [
            self.backoff_base_ms,
            self.backoff_max_ms,
            self.ready_warn_ms,
            self.ready_timeout_ms,
        ]
        .into_iter()
        .all(|ms| (1..=i32::MAX as u32).contains(&ms))
            && self.backoff_factor.is_finite()
            && self.backoff_factor >= 1.
    }

    fn delay(self, attempt: u32, jitter: f64) -> Duration {
        let cap = f64::from(self.backoff_max_ms).min(
            f64::from(self.backoff_base_ms)
                * self
                    .backoff_factor
                    .powf(f64::from(attempt.saturating_sub(1))),
        );
        Duration::from_secs_f64(cap * (1. + jitter.clamp(0., 1.)) / 2_000.)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GenerationId(u64);

impl GenerationId {
    /// Numeric generation for driver-local keyed cancellation state; ordering
    /// or persistence is not part of the contract.
    pub fn as_u64(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Connected,
    Disconnected,
    Connecting,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostInfo {
    pub home: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cancellation {
    Stop,
    Reconnect,
    NetworkChanged,
    ReadinessTimeout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    State(State),
    Start {
        id: GenerationId,
        retry: bool,
    },
    Connected {
        id: GenerationId,
        host: HostInfo,
    },
    SlowReadiness(GenerationId),
    Cancel {
        id: GenerationId,
        reason: Cancellation,
    },
}

#[derive(Clone, Copy)]
enum Phase {
    Waiting {
        warn: Option<MonotonicMillis>,
        timeout: MonotonicMillis,
    },
    Ready,
    Draining,
}

pub struct Controller {
    timing: Timing,
    next_id: u64,
    running: bool,
    online: bool,
    active: Option<(GenerationId, Phase)>,
    immediate: bool,
    retry_at: Option<MonotonicMillis>,
    attempt: u32,
    state: Option<State>,
}

impl Controller {
    pub fn new(timing: Timing) -> Result<Self, &'static str> {
        if !timing.valid() {
            return Err("invalid connection recovery timing");
        }
        Ok(Self {
            timing,
            next_id: 0,
            running: false,
            online: true,
            active: None,
            immediate: false,
            retry_at: None,
            attempt: 0,
            state: None,
        })
    }

    pub fn deadline(&self) -> Option<MonotonicMillis> {
        match self.active {
            Some((_, Phase::Waiting { warn, timeout })) => {
                Some(warn.map_or(timeout, |warn| warn.min(timeout)))
            }
            _ => self.retry_at,
        }
    }

    pub fn start(&mut self, now: MonotonicMillis) -> Vec<Effect> {
        if self.running {
            return vec![];
        }
        self.running = true;
        self.attempt = 0;
        let mut effects = vec![];
        if !self.online {
            self.emit(State::Disconnected, &mut effects);
        } else if self.active.is_none() {
            self.open(now, false, &mut effects);
        } else {
            self.immediate = true;
        }
        effects
    }

    pub fn stop(&mut self) -> Vec<Effect> {
        self.running = false;
        self.immediate = false;
        self.retry_at = None;
        let mut effects = vec![];
        self.cancel(Cancellation::Stop, &mut effects);
        effects
    }

    pub fn reconnect(&mut self, now: MonotonicMillis) -> Vec<Effect> {
        if !self.running {
            return vec![];
        }
        self.attempt = 0;
        self.retry_at = None;
        let mut effects = vec![];
        self.emit(State::Connecting, &mut effects);
        if self.active.is_some() {
            self.immediate = true;
            self.cancel(Cancellation::Reconnect, &mut effects);
        } else {
            self.open(now, true, &mut effects);
        }
        effects
    }

    pub fn network_available(
        &mut self,
        online: bool,
        now: MonotonicMillis,
        jitter: f64,
    ) -> Vec<Effect> {
        if self.online == online {
            return vec![];
        }
        self.online = online;
        self.attempt = 0;
        self.immediate = false;
        self.retry_at = None;
        let mut effects = vec![];
        if self.running {
            if online {
                self.emit(State::Connecting, &mut effects);
            } else {
                self.emit(State::Disconnected, &mut effects);
            }
            if self.active.is_some() {
                self.cancel(Cancellation::NetworkChanged, &mut effects);
            } else if online {
                self.schedule_retry(now, jitter, &mut effects);
            }
        }
        effects
    }

    pub fn ready(&mut self, id: GenerationId, host: HostInfo, now: MonotonicMillis) -> Vec<Effect> {
        if !matches!(self.active, Some((active, Phase::Waiting { .. })) if id == active) {
            return vec![];
        }
        if matches!(self.active, Some((_, Phase::Waiting { timeout, .. })) if now >= timeout) {
            return self.tick(now);
        }
        self.active = Some((id, Phase::Ready));
        self.attempt = 0;
        let mut effects = vec![];
        self.emit(State::Connected, &mut effects);
        effects.push(Effect::Connected { id, host });
        effects
    }

    pub fn ended(&mut self, id: GenerationId, now: MonotonicMillis, jitter: f64) -> Vec<Effect> {
        if !matches!(self.active, Some((active, _)) if id == active) {
            return vec![];
        }
        self.active = None;
        let mut effects = vec![];
        if self.running {
            if std::mem::take(&mut self.immediate) {
                self.open(now, true, &mut effects);
            } else if self.online {
                self.schedule_retry(now, jitter, &mut effects);
            } else {
                self.emit(State::Disconnected, &mut effects);
            }
        }
        effects
    }

    pub fn tick(&mut self, now: MonotonicMillis) -> Vec<Effect> {
        let mut effects = vec![];
        if let Some((id, Phase::Waiting { warn, timeout })) = self.active {
            if now >= timeout {
                self.cancel(Cancellation::ReadinessTimeout, &mut effects);
            } else if warn.is_some_and(|warn| now >= warn) {
                self.active = Some((
                    id,
                    Phase::Waiting {
                        warn: None,
                        timeout,
                    },
                ));
                effects.push(Effect::SlowReadiness(id));
            }
        } else if self.retry_at.is_some_and(|retry| now >= retry) {
            self.retry_at = None;
            self.open(now, true, &mut effects);
        }
        effects
    }

    fn emit(&mut self, state: State, effects: &mut Vec<Effect>) {
        if self.state != Some(state) {
            self.state = Some(state);
            effects.push(Effect::State(state));
        }
    }

    fn open(&mut self, now: MonotonicMillis, retry: bool, effects: &mut Vec<Effect>) {
        self.next_id += 1;
        let id = GenerationId(self.next_id);
        self.active = Some((
            id,
            Phase::Waiting {
                warn: Some(now.saturating_add(u64::from(self.timing.ready_warn_ms))),
                timeout: now.saturating_add(u64::from(self.timing.ready_timeout_ms)),
            },
        ));
        effects.push(Effect::Start { id, retry });
    }

    fn cancel(&mut self, reason: Cancellation, effects: &mut Vec<Effect>) {
        if let Some((id, Phase::Waiting { .. } | Phase::Ready)) = self.active {
            self.active = Some((id, Phase::Draining));
            effects.push(Effect::Cancel { id, reason });
        }
    }

    fn schedule_retry(&mut self, now: MonotonicMillis, jitter: f64, effects: &mut Vec<Effect>) {
        self.attempt = self.attempt.saturating_add(1);
        self.retry_at =
            Some(now.saturating_add(self.timing.delay(self.attempt, jitter).as_millis() as u64));
        self.emit(State::Connecting, effects);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_warns_once_and_waits_for_quiescence_before_retry() {
        let now = 0;
        let mut controller = Controller::new(Timing::default()).unwrap();
        let id = GenerationId(1);
        assert_eq!(controller.start(now), [Effect::Start { id, retry: false }]);
        let warning = controller.deadline().unwrap();
        assert_eq!(warning - now, 3_000);
        assert_eq!(controller.tick(warning), [Effect::SlowReadiness(id)]);
        assert!(controller.tick(warning).is_empty());
        let timeout = controller.deadline().unwrap();
        assert_eq!(timeout - now, 15_000);
        assert_eq!(
            controller.tick(timeout),
            [Effect::Cancel {
                id,
                reason: Cancellation::ReadinessTimeout
            }]
        );
        assert_eq!(controller.deadline(), None);
        assert!(
            controller
                .ready(
                    id,
                    HostInfo {
                        home: "/home".into()
                    },
                    timeout
                )
                .is_empty()
        );
        assert_eq!(
            controller.ended(id, timeout, 0.),
            [Effect::State(State::Connecting)]
        );
        assert_eq!(
            controller.tick(timeout + 250),
            [Effect::Start {
                id: GenerationId(2),
                retry: true
            }]
        );
    }

    #[test]
    fn offline_suspends_automatic_retries_but_manual_reconnect_replaces_in_place() {
        let now = 0;
        let mut controller = Controller::new(Timing::default()).unwrap();
        controller.start(now);
        let id = GenerationId(1);
        assert_eq!(
            controller.network_available(false, now, 0.5),
            [
                Effect::State(State::Disconnected),
                Effect::Cancel {
                    id,
                    reason: Cancellation::NetworkChanged
                },
            ]
        );
        assert!(controller.ended(id, now, 0.5).is_empty());
        assert_eq!(controller.deadline(), None);
        assert_eq!(
            controller.reconnect(now),
            [
                Effect::State(State::Connecting),
                Effect::Start {
                    id: GenerationId(2),
                    retry: true
                },
            ]
        );
        assert!(controller.ended(id, now, 0.5).is_empty());
        assert_eq!(
            controller.ended(GenerationId(2), now, 0.5),
            [Effect::State(State::Disconnected)]
        );
    }
}
