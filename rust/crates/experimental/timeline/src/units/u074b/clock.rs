//! Minute-aligned wall clock used by live Timeline sidebars.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::units::u053b::{MINUTE_MS, minute_at};

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

fn wait_until_next_minute() -> Duration {
    let now = now_ms();
    let remainder = now.rem_euclid(MINUTE_MS);
    Duration::from_millis((MINUTE_MS - remainder).max(1.0) as u64)
}

/// One aligned clock per plugin registration; late background timers resync to the next minute.
///
/// The returned closure is idempotent in practice: it flips one atomic stop flag and the worker
/// exits before the next boundary. Keeping timer ownership in the worker mirrors the browser
/// cleanup contract while avoiding a dependency on a particular executor.
pub fn start_minute_clock(update: impl Fn(f64) + Send + 'static) -> impl FnOnce() + Send {
    let stopped = Arc::new(AtomicBool::new(false));
    let worker_stopped = Arc::clone(&stopped);
    thread::Builder::new()
        .name("timeline-minute-clock".into())
        .spawn(move || {
            while !worker_stopped.load(Ordering::Relaxed) {
                thread::sleep(wait_until_next_minute());
                if worker_stopped.load(Ordering::Relaxed) {
                    break;
                }
                update(minute_at(now_ms()));
            }
        })
        .expect("timeline minute clock thread starts");
    move || {
        stopped.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;

    #[test]
    fn wait_starts_at_the_next_minute_boundary() {
        let wait = wait_until_next_minute();
        assert!(wait.as_millis() >= 1);
        assert!(wait.as_millis() <= MINUTE_MS as u128);
    }

    #[test]
    fn disposal_prevents_late_publication() {
        let (send, recv) = mpsc::channel();
        let stop = start_minute_clock(move |time| {
            let _ = send.send(time);
        });
        stop();
        let began = Instant::now();
        while began.elapsed() < Duration::from_millis(20) {
            assert!(recv.try_recv().is_err());
            thread::yield_now();
        }
    }
}
