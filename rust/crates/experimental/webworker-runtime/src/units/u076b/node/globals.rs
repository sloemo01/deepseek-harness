//! Global installation seams for crypto and timers.

use uuid::Uuid;

/// Cryptographically random UUIDv4 in the exact lowercase hyphenated form of
/// `crypto.randomUUID()`.
pub fn random_uuid() -> String {
    Uuid::new_v4().to_string()
}

/// The browser oracle conditionally patches `globalThis.crypto.randomUUID` on
/// insecure origins. Native Rust always has UUID generation through this typed
/// function, so installation is complete without mutating a global object.
pub fn install_crypto_globals() {}

pub use super::implemented::{
    AbortSignal, TimerHandle, install_timer_globals, next_timer_id, scheduler_wait,
    scheduler_yield, timer_set_immediate, timer_set_timeout,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_shape() {
        let id = random_uuid();
        assert_eq!(id.len(), 36);
        assert_eq!(id.as_bytes()[14], b'4');
        assert!(matches!(id.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }
}
