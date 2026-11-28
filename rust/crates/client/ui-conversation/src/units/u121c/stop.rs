//! Double-Escape stop sequencing, with timer ownership inside the sequence.

use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

/// Freshly resolved cancellation target. `generation` and `region` are opaque
/// native identity handles (for example `Arc::as_ptr` as usize); replacement
/// invalidates an earlier press exactly like object identity in the browser.
#[derive(Clone)]
pub struct StopTarget {
    pub session_id: String,
    pub turn: u64,
    pub generation: usize,
    pub region: usize,
    pub cancel: Arc<dyn Fn() + Send + Sync>,
}

struct Pending {
    target_identity: (String, u64, usize, usize),
    deadline: Instant,
}

struct State {
    first: Option<Pending>,
    timer_generation: u64,
}

/// One short-lived first Escape press, cleared before accepted cancellation runs.
pub struct StopSequence {
    interval_ms: Arc<dyn Fn() -> u64 + Send + Sync>,
    release: Arc<dyn Fn() + Send + Sync>,
    state: Arc<Mutex<State>>,
}

impl StopSequence {
    pub fn new(
        interval_ms: Arc<dyn Fn() -> u64 + Send + Sync>,
        release: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            interval_ms,
            release,
            state: Arc::new(Mutex::new(State {
                first: None,
                timer_generation: 0,
            })),
        }
    }

    /// Clear the first press and invalidate its expiry timer.
    pub fn reset(&self) {
        {
            let mut state = self.state.lock().expect("stop sequence poisoned");
            state.first = None;
            state.timer_generation += 1;
        }
        (self.release)();
    }

    fn reset_if_current(
        weak: Weak<Mutex<State>>,
        generation: u64,
        release: Arc<dyn Fn() + Send + Sync>,
    ) {
        let Some(state) = weak.upgrade() else { return };
        let expired = {
            let mut state = state.lock().expect("stop sequence poisoned");
            if state.timer_generation == generation && state.first.is_some() {
                state.first = None;
                state.timer_generation += 1;
                true
            } else {
                false
            }
        };
        if expired {
            release();
        }
    }

    /// Accept one eligible, non-repeated Escape against freshly resolved state.
    pub fn press(&self, target: StopTarget) -> bool {
        let interval_ms = (self.interval_ms)();
        let now = Instant::now();
        let first = {
            let mut state = self.state.lock().expect("stop sequence poisoned");
            let first = state.first.take();
            state.timer_generation += 1;
            first
        };
        // The oracle clears the pending press before either cancellation or
        // installation of the next first press, releasing watches in both paths.
        (self.release)();

        if let Some(first) = first {
            let same = first.target_identity.0 == target.session_id
                && first.target_identity.1 == target.turn
                && first.target_identity.2 == target.generation
                && first.target_identity.3 == target.region;
            if same && now <= first.deadline {
                (target.cancel)();
                return true;
            }
        }

        let generation = {
            let mut state = self.state.lock().expect("stop sequence poisoned");
            let generation = state.timer_generation;
            state.first = Some(Pending {
                target_identity: (
                    target.session_id,
                    target.turn,
                    target.generation,
                    target.region,
                ),
                deadline: now + Duration::from_millis(interval_ms),
            });
            generation
        };
        let weak = Arc::downgrade(&self.state);
        let release = Arc::clone(&self.release);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(interval_ms.saturating_add(1)));
            Self::reset_if_current(weak, generation, release);
        });
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn target(cancel: Arc<dyn Fn() + Send + Sync>) -> StopTarget {
        StopTarget {
            session_id: "s1".into(),
            turn: 1,
            generation: 1,
            region: 2,
            cancel,
        }
    }

    #[test]
    fn requires_two_independent_presses_inside_interval() {
        let releases = Arc::new(AtomicUsize::new(0));
        let releases_clone = Arc::clone(&releases);
        let sequence = StopSequence::new(
            Arc::new(|| 30),
            Arc::new(move || {
                releases_clone.fetch_add(1, Ordering::SeqCst);
            }),
        );
        let cancels = Arc::new(AtomicUsize::new(0));
        let cancel = {
            let cancels = Arc::clone(&cancels);
            Arc::new(move || {
                cancels.fetch_add(1, Ordering::SeqCst);
            }) as Arc<dyn Fn() + Send + Sync>
        };
        assert!(!sequence.press(target(cancel.clone())));
        thread::sleep(Duration::from_millis(5));
        assert!(sequence.press(target(cancel.clone())));
        assert_eq!(cancels.load(Ordering::SeqCst), 1);
        assert!(!sequence.press(target(cancel)));
    }

    #[test]
    fn expires_first_press_and_rereads_interval() {
        let interval = Arc::new(Mutex::new(15u64));
        let interval_clone = Arc::clone(&interval);
        let sequence = StopSequence::new(
            Arc::new(move || *interval_clone.lock().unwrap()),
            Arc::new(|| {}),
        );
        let cancel = Arc::new(|| {}) as Arc<dyn Fn() + Send + Sync>;
        assert!(!sequence.press(target(cancel.clone())));
        thread::sleep(Duration::from_millis(18));
        assert!(!sequence.press(target(cancel.clone())));
        *interval.lock().unwrap() = 50;
        assert!(sequence.press(target(cancel)));
    }

    #[test]
    fn does_not_combine_across_target_identity_changes() {
        let sequence = StopSequence::new(Arc::new(|| 100), Arc::new(|| {}));
        let count = Arc::new(AtomicUsize::new(0));
        let count_clone = Arc::clone(&count);
        let cancel = Arc::new(move || {
            count_clone.fetch_add(1, Ordering::SeqCst);
        }) as Arc<dyn Fn() + Send + Sync>;
        let first = target(cancel.clone());
        assert!(!sequence.press(first));
        let mut changed = target(cancel.clone());
        changed.turn = 2;
        assert!(!sequence.press(changed.clone()));
        assert!(sequence.press(changed));
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}
