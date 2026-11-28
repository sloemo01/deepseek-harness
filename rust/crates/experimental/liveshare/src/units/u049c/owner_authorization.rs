//! The host's half of one owner-authorization: a transaction the browser starts here, a
//! single-use code the Relay issues on its own origin, and the verifier only this host holds.
//!
//! Migration of `host/owner-authorization.ts`. The verifier never leaves the process: the Relay
//! is given its S256 challenge, and every binding — Relay, instance, origin, state — is checked
//! again at redemption. The transaction is consumed by exactly one completion.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rand::RngCore as _;
use rand::rngs::OsRng;
use sha2::{Digest as _, Sha256};

use crate::units::u049d::util::base64_url;

/// One authorization's lifetime; short because the owner completes it in the same browser
/// session.
pub const DEFAULT_OWNER_AUTHORIZATION_TTL_MS: i64 = 5 * 60 * 1000;

/// Why one owner-authorization attempt was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerAuthorizationRefusal {
    /// No transaction has this id, or it was already completed.
    UnknownTransaction,
    /// The transaction outlived its deadline.
    Expired,
    /// The request did not come from the page that began the transaction.
    OriginMismatch,
    /// The address in force is not the one this transaction authorized.
    RelayChanged,
    /// This host's instance is not the one the transaction was minted for.
    InstanceChanged,
}

impl OwnerAuthorizationRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnknownTransaction => "unknown-transaction",
            Self::Expired => "expired",
            Self::OriginMismatch => "origin-mismatch",
            Self::RelayChanged => "relay-changed",
            Self::InstanceChanged => "instance-changed",
        }
    }
}

/// One transaction the host began and is waiting to complete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerAuthorizationTransaction {
    /// Single-use identifier the Relay echoes back through the browser. It is also the
    /// transaction's key, so the browser carries exactly one opaque value.
    pub state: String,
    /// PKCE verifier, held only by this host; the Relay is given its S256 challenge.
    pub verifier: String,
    pub challenge: String,
    /// Relay address this transaction authorizes, normalized.
    pub relay: String,
    /// Host instance the credential will be minted for.
    pub instance_key: String,
    /// Exact page origin allowed to report the code back.
    pub origin: String,
    /// Epoch milliseconds after which the transaction is refused.
    pub expires_at: i64,
}

/// What one completed transaction hands the redemption step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletedOwnerAuthorization {
    pub relay: String,
    pub instance_key: String,
    pub verifier: String,
}

/// Outcome of completing a transaction: the verifier and its bindings, or a stable refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnerAuthorizationOutcome {
    Completed(CompletedOwnerAuthorization),
    Refused(OwnerAuthorizationRefusal),
}

impl OwnerAuthorizationOutcome {
    pub fn is_completed(&self) -> bool {
        matches!(self, Self::Completed(_))
    }
}

fn random_base64url(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    OsRng.fill_bytes(&mut buffer);
    base64_url(&buffer)
}

fn system_time_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

type Clock = Box<dyn Fn() -> i64 + Send + Sync>;

/// The transactions this host has begun and not yet completed.
///
/// Held in memory and keyed by id: a restart invalidates pending authorizations, which the
/// owner retries from the browser rather than the host resurrecting one it can no longer vouch
/// for.
pub struct OwnerAuthorizations {
    pending: Mutex<HashMap<String, OwnerAuthorizationTransaction>>,
    ttl_ms: i64,
    now: Clock,
}

impl Default for OwnerAuthorizations {
    fn default() -> Self {
        Self::new()
    }
}

impl OwnerAuthorizations {
    /// A store with the production clock and lifetime.
    pub fn new() -> Self {
        Self {
            pending: Mutex::new(HashMap::new()),
            ttl_ms: DEFAULT_OWNER_AUTHORIZATION_TTL_MS,
            now: Box::new(system_time_millis),
        }
    }

    /// A store with test overrides for the clock and the transaction lifetime.
    pub fn with_clock(ttl_ms: i64, now: Clock) -> Self {
        Self {
            pending: Mutex::new(HashMap::new()),
            ttl_ms,
            now,
        }
    }

    fn now(&self) -> i64 {
        (self.now)()
    }

    /// Begin one authorization for a Relay address, a host instance, and the page that asked.
    ///
    /// The verifier stays here and only its S256 challenge is published, so a code intercepted
    /// in transit is useless without this process.
    pub fn begin(
        &self,
        relay: impl Into<String>,
        instance_key: impl Into<String>,
        origin: impl Into<String>,
    ) -> OwnerAuthorizationTransaction {
        self.sweep();
        let verifier = random_base64url(32);
        let challenge = base64_url(&Sha256::digest(verifier.as_bytes()));
        let transaction = OwnerAuthorizationTransaction {
            state: random_base64url(16),
            verifier,
            challenge,
            relay: relay.into(),
            instance_key: instance_key.into(),
            origin: origin.into(),
            expires_at: self.now() + self.ttl_ms,
        };
        self.pending
            .lock()
            .expect("owner authorization store poisoned")
            .insert(transaction.state.clone(), transaction.clone());
        transaction
    }

    /// Complete one authorization, checking every binding the browser could have altered.
    ///
    /// The transaction is consumed only by a completion that passes: a mismatched state, origin,
    /// relay, or instance leaves it pending so the owner can retry the same attempt.
    pub fn complete(
        &self,
        state: &str,
        origin: Option<&str>,
        relay: &str,
        instance_key: &str,
    ) -> OwnerAuthorizationOutcome {
        let mut pending = self
            .pending
            .lock()
            .expect("owner authorization store poisoned");
        let Some(transaction) = pending.get(state).cloned() else {
            return OwnerAuthorizationOutcome::Refused(
                OwnerAuthorizationRefusal::UnknownTransaction,
            );
        };
        if self.now() >= transaction.expires_at {
            pending.remove(&transaction.state);
            return OwnerAuthorizationOutcome::Refused(OwnerAuthorizationRefusal::Expired);
        }
        if origin != Some(transaction.origin.as_str()) {
            return OwnerAuthorizationOutcome::Refused(OwnerAuthorizationRefusal::OriginMismatch);
        }
        if relay != transaction.relay {
            return OwnerAuthorizationOutcome::Refused(OwnerAuthorizationRefusal::RelayChanged);
        }
        if instance_key != transaction.instance_key {
            return OwnerAuthorizationOutcome::Refused(OwnerAuthorizationRefusal::InstanceChanged);
        }
        pending.remove(&transaction.state);
        OwnerAuthorizationOutcome::Completed(CompletedOwnerAuthorization {
            relay: transaction.relay,
            instance_key: transaction.instance_key,
            verifier: transaction.verifier,
        })
    }

    /// Drop one pending authorization the browser abandoned.
    ///
    /// A cancelled attempt leaves no credential and nothing to redeem: the verifier is gone, so
    /// a code minted for it afterwards can no longer be exchanged. Returns true when this host
    /// was still waiting for that transaction.
    pub fn cancel(&self, state: &str) -> bool {
        self.pending
            .lock()
            .expect("owner authorization store poisoned")
            .remove(state)
            .is_some()
    }

    /// Drop expired transactions so a long-lived host keeps only what can still complete.
    fn sweep(&self) {
        let now = self.now();
        self.pending
            .lock()
            .expect("owner authorization store poisoned")
            .retain(|_, transaction| now < transaction.expires_at);
    }
}

/// The URL a browser opens, on the Relay's own origin, to sign in and then confirm this
/// authorization.
pub fn owner_authorize_url(
    relay: &str,
    state: &str,
    challenge: &str,
    instance_key: &str,
    origin: &str,
) -> String {
    let mut url = reqwest::Url::parse(&format!("{relay}/__liveshare/owner-authorize"))
        .expect("a normalized relay URL always parses with a fixed path appended");
    url.query_pairs_mut()
        .append_pair("state", state)
        .append_pair("code_challenge", challenge)
        .append_pair("instance", instance_key)
        .append_pair("origin", origin);
    url.as_str().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> OwnerAuthorizations {
        OwnerAuthorizations::new()
    }

    #[test]
    fn begin_publishes_only_the_challenge() {
        let authorizations = store();
        let transaction =
            authorizations.begin("https://relay.example", "instance", "https://app.example");
        assert_ne!(transaction.verifier, transaction.challenge);
        assert!(!transaction.state.is_empty());
        assert!(!transaction.verifier.is_empty());
        assert!(!transaction.challenge.is_empty());
        assert!(!transaction.verifier.contains('+'));
        assert!(!transaction.verifier.contains('/'));
        assert!(!transaction.verifier.contains('='));
    }

    #[test]
    fn completion_consumes_exactly_one_transaction() {
        let authorizations = store();
        let transaction =
            authorizations.begin("https://relay.example", "instance", "https://app.example");
        let outcome = authorizations.complete(
            &transaction.state,
            Some("https://app.example"),
            "https://relay.example",
            "instance",
        );
        match outcome {
            OwnerAuthorizationOutcome::Completed(completed) => {
                assert_eq!(completed.verifier, transaction.verifier);
                assert_eq!(completed.relay, "https://relay.example");
                assert_eq!(completed.instance_key, "instance");
            }
            OwnerAuthorizationOutcome::Refused(_) => panic!("expected completion"),
        }
        assert_eq!(
            authorizations.complete(
                &transaction.state,
                Some("https://app.example"),
                "https://relay.example",
                "instance",
            ),
            OwnerAuthorizationOutcome::Refused(OwnerAuthorizationRefusal::UnknownTransaction),
        );
    }

    #[test]
    fn mismatches_leave_the_transaction_pending() {
        let authorizations = store();
        let transaction =
            authorizations.begin("https://relay.example", "instance", "https://app.example");
        assert_eq!(
            authorizations.complete(
                &transaction.state,
                None,
                "https://relay.example",
                "instance"
            ),
            OwnerAuthorizationOutcome::Refused(OwnerAuthorizationRefusal::OriginMismatch),
        );
        assert_eq!(
            authorizations.complete(
                &transaction.state,
                Some("https://evil.example"),
                "https://relay.example",
                "instance",
            ),
            OwnerAuthorizationOutcome::Refused(OwnerAuthorizationRefusal::OriginMismatch),
        );
        assert_eq!(
            authorizations.complete(
                &transaction.state,
                Some("https://app.example"),
                "https://other.example",
                "instance",
            ),
            OwnerAuthorizationOutcome::Refused(OwnerAuthorizationRefusal::RelayChanged),
        );
        assert_eq!(
            authorizations.complete(
                &transaction.state,
                Some("https://app.example"),
                "https://relay.example",
                "other-instance",
            ),
            OwnerAuthorizationOutcome::Refused(OwnerAuthorizationRefusal::InstanceChanged),
        );
        assert!(
            authorizations
                .complete(
                    &transaction.state,
                    Some("https://app.example"),
                    "https://relay.example",
                    "instance",
                )
                .is_completed()
        );
    }

    #[test]
    fn expiry_is_judged_against_the_store_clock() {
        let now = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(1_000));
        let clock = {
            let now = now.clone();
            move || now.load(std::sync::atomic::Ordering::SeqCst)
        };
        let authorizations = OwnerAuthorizations::with_clock(100, Box::new(clock));
        let transaction =
            authorizations.begin("https://relay.example", "instance", "https://app.example");
        now.store(1_100, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            authorizations.complete(
                &transaction.state,
                Some("https://app.example"),
                "https://relay.example",
                "instance",
            ),
            OwnerAuthorizationOutcome::Refused(OwnerAuthorizationRefusal::Expired),
        );
    }

    #[test]
    fn cancel_reports_whether_the_host_was_waiting() {
        let authorizations = store();
        let transaction =
            authorizations.begin("https://relay.example", "instance", "https://app.example");
        assert!(authorizations.cancel(&transaction.state));
        assert!(!authorizations.cancel(&transaction.state));
    }

    #[test]
    fn authorize_url_carries_the_transaction_bindings() {
        let url = owner_authorize_url(
            "https://relay.example",
            "state-value",
            "challenge-value",
            "instance-value",
            "https://app.example",
        );
        assert!(url.starts_with("https://relay.example/__liveshare/owner-authorize?"));
        assert!(url.contains("state=state-value"));
        assert!(url.contains("code_challenge=challenge-value"));
        assert!(url.contains("instance=instance-value"));
        assert!(url.contains("origin=https%3A%2F%2Fapp.example"));
    }
}
