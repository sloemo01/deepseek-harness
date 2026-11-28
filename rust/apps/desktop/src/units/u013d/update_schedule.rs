//! Completion-based ordinary update polling with capped randomized backoff.

use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

use dsh_prelude::{
    anyhow::{Result, anyhow, ensure},
    async_trait,
    futures::FutureExt,
    tokio::task::JoinHandle,
};

use super::ipc::{DesktopUpdateFailedOperation, DesktopUpdatePhase, DesktopUpdateState};

/// Validated polling delays; `max_backoff_ms` caps the final randomized delay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DesktopUpdateScheduleConfig {
    pub interval_ms: f64,
    pub max_backoff_ms: f64,
    pub jitter: f64,
}

/// Read a duration that platform timers accept without clamping.
pub fn resolve_duration_ms(
    env: &HashMap<String, String>,
    name: &str,
    fallback: u32,
) -> Result<u32> {
    let value = match env.get(name) {
        Some(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                0.0
            } else {
                trimmed.parse::<f64>().unwrap_or(f64::NAN)
            }
        }
        None => f64::from(fallback),
    };
    ensure!(
        value.is_finite() && value.fract() == 0.0 && (1_000.0..=2_147_483_647.0).contains(&value),
        "{name} must be an integer from 1000 through 2147483647"
    );
    Ok(value as u32)
}

/// Resolve ordinary-update polling settings without changing mandatory-policy scheduling.
pub fn resolve_desktop_update_schedule_config(
    env: &HashMap<String, String>,
) -> Result<DesktopUpdateScheduleConfig> {
    let interval_ms = resolve_duration_ms(env, "DSH_DESKTOP_UPDATE_CHECK_INTERVAL_MS", 600_000)?;
    let max_fallback = interval_ms.max(3_600_000);
    let max_backoff_ms =
        resolve_duration_ms(env, "DSH_DESKTOP_UPDATE_CHECK_MAX_BACKOFF_MS", max_fallback)?;
    let jitter = env
        .get("DSH_DESKTOP_UPDATE_CHECK_JITTER")
        .map_or(0.2, |value| value.parse::<f64>().unwrap_or(f64::NAN));
    ensure!(
        jitter.is_finite() && (0.0..=1.0).contains(&jitter) && max_backoff_ms >= interval_ms,
        "desktop update: check jitter must be in [0, 1] and max backoff must cover the check interval"
    );
    Ok(DesktopUpdateScheduleConfig {
        interval_ms: f64::from(interval_ms),
        max_backoff_ms: f64::from(max_backoff_ms),
        jitter,
    })
}

/// Coordinator seam owned by the ordinary update unit.
#[async_trait]
pub trait DesktopUpdateCoordinator: Send + Sync {
    async fn state(&self) -> DesktopUpdateState;
    async fn check(&self, manual: bool) -> Result<DesktopUpdateState>;
}

type SharedResult = std::result::Result<DesktopUpdateState, String>;
type SharedCheck = futures::future::Shared<Pin<Box<dyn Future<Output = SharedResult> + Send>>>;

struct Inner {
    timer: Option<JoinHandle<()>>,
    pending: Option<SharedCheck>,
    active_checks: usize,
    disposed: bool,
    next_check: f64,
    delay: f64,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            timer: None,
            pending: None,
            active_checks: 0,
            disposed: false,
            next_check: f64::NEG_INFINITY,
            delay: 0.0,
        }
    }
}

fn monotonic_clock() -> impl Fn() -> f64 + Send + Sync {
    let start = std::time::Instant::now();
    move || start.elapsed().as_secs_f64() * 1000.0
}

/// One completion-based deadline shared by periodic, foreground, resume and explicit checks.
pub struct DesktopUpdateSchedule {
    updates: Arc<dyn DesktopUpdateCoordinator>,
    config: DesktopUpdateScheduleConfig,
    random: Arc<dyn Fn() -> f64 + Send + Sync>,
    now: Arc<dyn Fn() -> f64 + Send + Sync>,
    inner: Arc<Mutex<Inner>>,
}

impl DesktopUpdateSchedule {
    pub fn new(
        updates: Arc<dyn DesktopUpdateCoordinator>,
        config: DesktopUpdateScheduleConfig,
        random: impl Fn() -> f64 + Send + Sync + 'static,
        now: Option<Arc<dyn Fn() -> f64 + Send + Sync>>,
    ) -> Arc<Self> {
        let delay = config.interval_ms;
        Arc::new(Self {
            updates,
            config,
            random: Arc::new(random),
            now: now.unwrap_or_else(|| Arc::new(monotonic_clock())),
            inner: Arc::new(Mutex::new(Inner {
                delay,
                ..Inner::default()
            })),
        })
    }

    /// Start immediately when due; explicit requests bypass the deadline and share in-flight work.
    pub async fn check(self: &Arc<Self>, manual: bool, force: bool) -> Result<DesktopUpdateState> {
        enum Action {
            Join(SharedCheck),
            Current,
            Start(SharedCheck),
        }
        let action = {
            let mut inner = self.inner.lock().expect("update schedule poisoned");
            if inner.disposed {
                return Err(anyhow!("desktop update: polling is disposed"));
            }
            if let Some(pending) = &inner.pending {
                if !manual {
                    Action::Join(pending.clone())
                } else {
                    Action::Start(self.spawn_check(manual, &mut inner))
                }
            } else if !force && (self.now)() < inner.next_check {
                Action::Current
            } else {
                if let Some(timer) = inner.timer.take() {
                    timer.abort();
                }
                Action::Start(self.spawn_check(manual, &mut inner))
            }
        };
        match action {
            Action::Join(pending) | Action::Start(pending) => {
                pending.await.map_err(|error| anyhow!(error))
            }
            Action::Current => Ok(self.updates.state().await),
        }
    }

    fn spawn_check(self: &Arc<Self>, manual: bool, inner: &mut Inner) -> SharedCheck {
        inner.active_checks += 1;
        let updates = Arc::clone(&self.updates);
        let weak = Arc::downgrade(self);
        let task = dsh_prelude::tokio::spawn(async move {
            dsh_prelude::tokio::task::yield_now().await;
            if let Some(schedule) = weak.upgrade() {
                if schedule.disposed() {
                    schedule.complete(true);
                    return Err("desktop update: polling is disposed".to_owned());
                }
            } else {
                return Err("desktop update: polling is disposed".to_owned());
            }
            let outcome = updates.check(manual).await;
            let failed = match &outcome {
                Ok(state) => {
                    state.phase == DesktopUpdatePhase::Error
                        && state.failed_operation == Some(DesktopUpdateFailedOperation::Check)
                }
                Err(_) => true,
            };
            if let Some(schedule) = weak.upgrade() {
                schedule.complete(failed);
            }
            outcome.map_err(|error| error.to_string())
        });
        let shared = async move {
            match task.await {
                Ok(result) => result,
                Err(error) => Err(format!("desktop update check task failed: {error}")),
            }
        }
        .boxed()
        .shared();
        inner.pending = Some(shared.clone());
        shared
    }

    fn disposed(&self) -> bool {
        self.inner
            .lock()
            .expect("update schedule poisoned")
            .disposed
    }

    fn complete(self: &Arc<Self>, failed: bool) {
        let timer_seed;
        {
            let mut inner = self.inner.lock().expect("update schedule poisoned");
            inner.active_checks = inner.active_checks.saturating_sub(1);
            if inner.active_checks != 0 {
                return;
            }
            inner.pending = None;
            if inner.disposed {
                return;
            }
            inner.delay = if failed {
                (inner.delay * 2.0).min(self.config.max_backoff_ms)
            } else {
                self.config.interval_ms
            };
            let lower = (inner.delay * (1.0 - self.config.jitter)).max(1_000.0);
            let upper = (inner.delay * (1.0 + self.config.jitter)).min(self.config.max_backoff_ms);
            let delay = (lower + (upper - lower) * (self.random)()).round();
            inner.next_check = (self.now)() + delay;
            timer_seed = Some(delay);
        }
        if let Some(delay) = timer_seed {
            let weak = Arc::downgrade(self);
            let timer = dsh_prelude::tokio::spawn(async move {
                dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(
                    delay.max(0.0) as u64
                ))
                .await;
                if let Some(schedule) = weak.upgrade() {
                    if let Err(error) = schedule.check(false, true).await {
                        dsh_prelude::tracing::error!(%error, "desktop update polling failed");
                    }
                }
            });
            self.inner.lock().expect("update schedule poisoned").timer = Some(timer);
        }
    }

    /// Stop timers and prevent late completion from rearming.
    pub fn dispose(&self) {
        let mut inner = self.inner.lock().expect("update schedule poisoned");
        inner.disposed = true;
        if let Some(timer) = inner.timer.take() {
            timer.abort();
        }
    }
}

/// Randomized completion delay exactly as the TypeScript scheduler computes it.
pub fn update_schedule_delay(
    config: DesktopUpdateScheduleConfig,
    previous_delay: f64,
    failed: bool,
    sample: f64,
) -> f64 {
    let delay = if failed {
        (previous_delay * 2.0).min(config.max_backoff_ms)
    } else {
        config.interval_ms
    };
    let lower = (delay * (1.0 - config.jitter)).max(1_000.0);
    let upper = (delay * (1.0 + config.jitter)).min(config.max_backoff_ms);
    (lower + (upper - lower) * sample).round()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_defaults_and_explicit_long_interval() {
        assert_eq!(
            resolve_desktop_update_schedule_config(&HashMap::new()).unwrap(),
            DesktopUpdateScheduleConfig {
                interval_ms: 600_000.0,
                max_backoff_ms: 3_600_000.0,
                jitter: 0.2
            }
        );
        let env = HashMap::from([(
            "DSH_DESKTOP_UPDATE_CHECK_INTERVAL_MS".into(),
            "7200000".into(),
        )]);
        assert_eq!(
            resolve_desktop_update_schedule_config(&env)
                .unwrap()
                .max_backoff_ms,
            7_200_000.0
        );
    }

    #[test]
    fn rejects_invalid_durations_and_jitter() {
        for (key, value) in [
            ("DSH_DESKTOP_UPDATE_CHECK_INTERVAL_MS", "0"),
            ("DSH_DESKTOP_UPDATE_CHECK_INTERVAL_MS", "1.5"),
            ("DSH_DESKTOP_UPDATE_CHECK_INTERVAL_MS", "2147483648"),
            ("DSH_DESKTOP_UPDATE_CHECK_INTERVAL_MS", ""),
            ("DSH_DESKTOP_UPDATE_CHECK_MAX_BACKOFF_MS", "1000"),
            ("DSH_DESKTOP_UPDATE_CHECK_MAX_BACKOFF_MS", "Infinity"),
            ("DSH_DESKTOP_UPDATE_CHECK_JITTER", "-0.1"),
            ("DSH_DESKTOP_UPDATE_CHECK_JITTER", "1.1"),
            ("DSH_DESKTOP_UPDATE_CHECK_JITTER", "NaN"),
        ] {
            assert!(
                resolve_desktop_update_schedule_config(&HashMap::from([(
                    key.into(),
                    value.into()
                )]))
                .is_err(),
                "{key}={value}"
            );
        }
    }

    #[test]
    fn computes_completion_backoff_with_final_cap() {
        let config = DesktopUpdateScheduleConfig {
            interval_ms: 10_000.0,
            max_backoff_ms: 40_000.0,
            jitter: 0.2,
        };
        assert_eq!(
            update_schedule_delay(config, 10_000.0, false, 0.5),
            10_000.0
        );
        assert_eq!(update_schedule_delay(config, 10_000.0, true, 0.0), 16_000.0);
        assert_eq!(update_schedule_delay(config, 40_000.0, true, 1.0), 40_000.0);
    }
}
