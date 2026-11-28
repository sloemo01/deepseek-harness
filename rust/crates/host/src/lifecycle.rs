//! Host readiness and restart generations, independent of the HTTP server.
//!
//! Oracles: `apps/cli/src/profile-boot.ts` (ready only after bind),
//! `apps/desktop/src/backend-controller.ts` (attempt ownership across retries).

use std::{fmt, net::SocketAddr};
use tokio::sync::watch;

/// One Host run. `Ready` carries the bound loopback address, never a spawn or health bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Starting,
    Ready(SocketAddr),
    Stopping,
    Stopped,
}

impl Phase {
    pub fn is_ready(self) -> bool {
        matches!(self, Self::Ready(_))
    }

    pub fn is_ending(self) -> bool {
        matches!(self, Self::Stopping | Self::Stopped)
    }
}

/// The Host stopped before it published readiness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NeverReady;

impl fmt::Display for NeverReady {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("dsh host stopped before it became ready")
    }
}

impl std::error::Error for NeverReady {}

/// Single-use phase cell: `Starting → Ready → Stopping → Stopped`, with
/// `Starting → Stopping/Stopped` for runs cancelled before binding.
#[derive(Debug)]
pub struct Lifecycle {
    phase: watch::Sender<Phase>,
}

impl Default for Lifecycle {
    fn default() -> Self {
        Self {
            phase: watch::channel(Phase::Starting).0,
        }
    }
}

impl Lifecycle {
    pub fn phase(&self) -> Phase {
        *self.phase.borrow()
    }

    pub fn subscribe(&self) -> watch::Receiver<Phase> {
        self.phase.subscribe()
    }

    pub fn is_ready(&self) -> bool {
        self.phase().is_ready()
    }

    /// Resolve with the bound address, or fail once the run ends without binding.
    pub async fn ready(&self) -> Result<SocketAddr, NeverReady> {
        wait_ready(self.subscribe()).await
    }

    /// Publish readiness once. Returns false when the run already left `Starting`.
    pub fn mark_ready(&self, address: SocketAddr) -> bool {
        self.phase.send_if_modified(|phase| {
            if *phase != Phase::Starting {
                return false;
            }
            *phase = Phase::Ready(address);
            true
        })
    }

    /// Stop admitting new work. Idempotent; never moves `Stopped` backwards.
    pub fn mark_stopping(&self) {
        self.phase.send_if_modified(|phase| {
            if phase.is_ending() {
                return false;
            }
            *phase = Phase::Stopping;
            true
        });
    }

    pub fn mark_stopped(&self) {
        self.phase.send_replace(Phase::Stopped);
    }
}

pub async fn wait_ready(mut phase: watch::Receiver<Phase>) -> Result<SocketAddr, NeverReady> {
    let settled = phase
        .wait_for(|phase| phase.is_ready() || phase.is_ending())
        .await
        .map_err(|_| NeverReady)?;
    match *settled {
        Phase::Ready(address) => Ok(address),
        _ => Err(NeverReady),
    }
}

/// Monotonic identity of one backend attempt. Events and failures from an
/// older generation are stale once a restart allocates a newer one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Generation(u64);

impl Generation {
    pub const FIRST: Self = Self(1);

    pub fn get(self) -> u64 {
        self.0
    }

    #[must_use]
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl fmt::Display for Generation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn readiness_is_single_use_and_cancellation_rejects_waiters() {
        let lifecycle = Lifecycle::default();
        let address = SocketAddr::from(([127, 0, 0, 1], 4100));
        assert!(lifecycle.mark_ready(address));
        assert!(!lifecycle.mark_ready(address));
        assert_eq!(lifecycle.ready().await, Ok(address));
        lifecycle.mark_stopping();
        lifecycle.mark_stopped();
        lifecycle.mark_stopping();
        assert_eq!(lifecycle.phase(), Phase::Stopped);
        assert_eq!(lifecycle.ready().await, Err(NeverReady));

        let cancelled = Lifecycle::default();
        let waiter = wait_ready(cancelled.subscribe());
        cancelled.mark_stopping();
        assert_eq!(waiter.await, Err(NeverReady));
        assert!(!cancelled.mark_ready(address));
    }

    #[test]
    fn generations_are_ordered() {
        assert!(Generation::FIRST.next() > Generation::FIRST);
        assert_eq!(Generation::FIRST.next().get(), 2);
    }
}
