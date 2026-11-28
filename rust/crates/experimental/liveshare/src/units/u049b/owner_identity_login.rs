//! Owner identity status and the one Relay sign-in attempt owned by the share dialog.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use dsh_ui_prelude::Locale;

use crate::units::u049a::{
    ClientOwnerIdentityState, ClientOwnerIdentityStatus, liveshare_t, read_owner_identity,
    unknown_owner_identity,
};

/// What one sign-in attempt is doing, in the exact host vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OwnerLoginPhase {
    Opening,
    Waiting,
    Verifying,
    Verified,
    Failed,
}

/// Why one attempt ended without a verified identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OwnerLoginFailure {
    Blocked,
    Cancelled,
    Expired,
    Mismatch,
    Replayed,
    Unavailable,
    Failed,
}

/// One sign-in attempt's state, or none while no attempt was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerLoginAttempt {
    pub phase: OwnerLoginPhase,
    pub failure: Option<OwnerLoginFailure>,
}

/// Label a verified subject that carries no display name.
pub fn identity_subject_label(subject_id: &str) -> String {
    let trimmed = subject_id.trim();
    let tail = trimmed.rsplit(':').next().unwrap_or(trimmed);
    if tail.is_empty() {
        trimmed.to_owned()
    } else {
        tail.to_owned()
    }
}

/// Whether the host reported an identity that must be verified before creation.
pub fn owner_needs_verification(status: &ClientOwnerIdentityStatus) -> bool {
    matches!(
        status.state,
        ClientOwnerIdentityState::Expired
            | ClientOwnerIdentityState::Unverified
            | ClientOwnerIdentityState::RelayChanged
    )
}

/// Name the verified identity row shows; a subject-less identity has no invented name.
pub fn owner_identity_name(status: &ClientOwnerIdentityStatus) -> String {
    if let Some(display_name) = &status.display_name {
        return display_name.clone();
    }
    status
        .subject_id
        .as_deref()
        .map(identity_subject_label)
        .unwrap_or_default()
}

/// What a non-verified identity row states instead of a name.
pub fn owner_identity_state_line(status: &ClientOwnerIdentityStatus, locale: Locale) -> String {
    let key = match status.state {
        ClientOwnerIdentityState::Expired => "dialog.identity.expired",
        ClientOwnerIdentityState::RelayChanged => "dialog.identity.relayChanged",
        ClientOwnerIdentityState::RelayUnsupported => "dialog.identity.relayUnsupported",
        ClientOwnerIdentityState::Unverified => "dialog.identity.unverified",
        ClientOwnerIdentityState::Verified | ClientOwnerIdentityState::Unknown => {
            "dialog.identity.unknown"
        }
    };
    liveshare_t(locale, key, &[])
}

/// Credential expiry detail, with the renewal note when reported. Time presentation is
/// supplied by the shell because native locale date formatting is platform-owned.
pub fn owner_identity_tooltip(
    status: &ClientOwnerIdentityStatus,
    locale: Locale,
    format_time: impl FnOnce(&str) -> String,
) -> Option<String> {
    if status.state != ClientOwnerIdentityState::Verified {
        return None;
    }
    let expires_at = status.expires_at.as_deref()?;
    let expiry = liveshare_t(
        locale,
        "dialog.identity.expires",
        &[("time", &format_time(expires_at))],
    );
    if status.renewed {
        Some(format!(
            "{expiry} · {}",
            liveshare_t(locale, "dialog.identity.renewed", &[])
        ))
    } else {
        Some(expiry)
    }
}

/// Copy for the phase of the attempt in flight and the reason a failed one states.
pub fn owner_login_line(
    phase: OwnerLoginPhase,
    failure: Option<OwnerLoginFailure>,
    locale: Locale,
) -> String {
    let key = match phase {
        OwnerLoginPhase::Opening => "dialog.identity.loginOpening",
        OwnerLoginPhase::Waiting => "dialog.identity.loginWaiting",
        OwnerLoginPhase::Verifying => "dialog.identity.loginVerifying",
        OwnerLoginPhase::Verified | OwnerLoginPhase::Failed => match failure {
            Some(OwnerLoginFailure::Cancelled) => "dialog.identity.loginCancelled",
            Some(OwnerLoginFailure::Expired) => "dialog.identity.loginExpired",
            Some(OwnerLoginFailure::Mismatch) => "dialog.identity.loginMismatch",
            Some(OwnerLoginFailure::Replayed) => "dialog.identity.loginReplayed",
            Some(OwnerLoginFailure::Unavailable) => "dialog.identity.loginUnavailable",
            Some(OwnerLoginFailure::Blocked) => "dialog.identity.loginBlocked",
            Some(OwnerLoginFailure::Failed) | None => "dialog.identity.loginFailed",
        },
    };
    liveshare_t(locale, key, &[])
}

/// Framework-independent owner identity/sign-in state.
#[derive(Clone, Debug)]
pub struct OwnerIdentityLoginState {
    pub status: ClientOwnerIdentityStatus,
    pub login: Option<OwnerLoginAttempt>,
}

impl Default for OwnerIdentityLoginState {
    fn default() -> Self {
        Self {
            status: unknown_owner_identity(),
            login: None,
        }
    }
}

impl OwnerIdentityLoginState {
    pub fn busy(&self) -> bool {
        self.login.is_some_and(|login| {
            !matches!(
                login.phase,
                OwnerLoginPhase::Failed | OwnerLoginPhase::Verified
            )
        })
    }

    pub fn needs_verification(&self) -> bool {
        owner_needs_verification(&self.status)
    }
}

/// Narrow reader face of the owner-shares Remote used by this state machine.
#[async_trait]
pub trait OwnerIdentityReader: Send + Sync {
    async fn identity(&self, relay: &str) -> Result<Option<Value>, String>;
}

/// Narrow login-flow seam. The shell supplies the owner-login implementation: it mints the
/// host transaction, opens the native/browser sign-in surface, reports phases, and returns a
/// cancel closure. This trait is deliberately no wider than the hook's dependency.
pub trait OwnerLoginStarter: Send + Sync {
    fn start(
        &self,
        relay: &str,
        report: Box<dyn Fn(OwnerLoginPhase, Option<OwnerLoginFailure>) + Send + Sync + 'static>,
    ) -> Box<dyn FnOnce() + Send + 'static>;
}

/// Events a shell observes when sign-in state changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerIdentityLoginEvent {
    AttemptChanged(OwnerLoginAttempt),
    Verified,
}

/// Controller mirroring the hook's cancellation, relay-keyed refresh, and attempt ownership.
pub struct OwnerIdentityLoginController {
    state: Arc<Mutex<OwnerIdentityLoginState>>,
    read_generation: Arc<AtomicU64>,
    cancel_login: Mutex<Option<Box<dyn FnOnce() + Send + 'static>>>,
    verified_callback: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync + 'static>>>>,
}

impl Clone for OwnerIdentityLoginController {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
            read_generation: self.read_generation.clone(),
            cancel_login: Mutex::new(None),
            verified_callback: self.verified_callback.clone(),
        }
    }
}

impl Default for OwnerIdentityLoginController {
    fn default() -> Self {
        Self::new()
    }
}

impl OwnerIdentityLoginController {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(OwnerIdentityLoginState::default())),
            read_generation: Arc::new(AtomicU64::new(0)),
            cancel_login: Mutex::new(None),
            verified_callback: Arc::new(Mutex::new(None)),
        }
    }

    /// Hook invoked before the identity re-read when an attempt verifies. The shell uses this to
    /// clear dependent relay-permission state and start its async refresh, exactly as the React
    /// `onVerified` callback does.
    pub fn set_on_verified(&self, callback: Arc<dyn Fn() + Send + Sync + 'static>) {
        *self
            .verified_callback
            .lock()
            .expect("verified callback poisoned") = Some(callback);
    }

    pub fn snapshot(&self) -> OwnerIdentityLoginState {
        self.state
            .lock()
            .expect("owner identity state poisoned")
            .clone()
    }

    /// Project a relay change exactly like the hook: a same-address read in flight keeps its
    /// status; a different address is unknown until the host answers for that address.
    pub fn relay_changed(&self, relay: &str) {
        let mut state = self.state.lock().expect("owner identity state poisoned");
        if state.status.relay != relay {
            state.status = crate::units::u049a::read_owner_identity(None, relay);
        }
    }

    /// Re-read identity for the address in force. Later generations win; refused and failed
    /// reads both become the host-authoritative unknown state for that relay.
    pub async fn refresh<R: OwnerIdentityReader + ?Sized>(&self, reader: &R, relay: &str) {
        let generation = self.read_generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.relay_changed(relay);
        let answer = reader.identity(relay).await;
        if self.read_generation.load(Ordering::SeqCst) != generation {
            return;
        }
        let status = match answer {
            Ok(value) => read_owner_identity(value.as_ref(), relay),
            Err(_) => read_owner_identity(None, relay),
        };
        self.state
            .lock()
            .expect("owner identity state poisoned")
            .status = status;
    }

    /// Focus/visibility refreshes are skipped while the page is hidden. The caller performs
    /// an async refresh when this returns true.
    pub fn focus_or_visibility_changed(&self, document_hidden: bool) -> bool {
        !document_hidden
    }

    /// Start the one sign-in attempt this dialog runs, cancelling any predecessor first.
    pub fn begin<S: OwnerLoginStarter + ?Sized>(
        &self,
        starter: &S,
        relay: &str,
    ) -> Option<OwnerLoginAttempt> {
        if relay.is_empty() {
            return None;
        }
        if let Some(cancel) = self
            .cancel_login
            .lock()
            .expect("login cancel poisoned")
            .take()
        {
            cancel();
        }
        let attempt = OwnerLoginAttempt {
            phase: OwnerLoginPhase::Opening,
            failure: None,
        };
        self.state
            .lock()
            .expect("owner identity state poisoned")
            .login = Some(attempt);
        let state = self.state.clone();
        let read_generation = self.read_generation.clone();
        let verified_callback = self.verified_callback.clone();
        let cancel = starter.start(
            relay,
            Box::new(move |phase, failure| {
                state.lock().expect("owner identity state poisoned").login =
                    Some(OwnerLoginAttempt { phase, failure });
                if phase == OwnerLoginPhase::Verified {
                    if let Some(callback) = verified_callback
                        .lock()
                        .expect("verified callback poisoned")
                        .as_ref()
                    {
                        callback();
                    }
                    // The host answer remains authoritative; invalidate any older identity read so
                    // the shell's refresh observes the credential this attempt just installed.
                    read_generation.fetch_add(1, Ordering::SeqCst);
                }
            }),
        );
        *self.cancel_login.lock().expect("login cancel poisoned") = Some(cancel);
        Some(attempt)
    }

    /// Closing the dialog ends the one attempt it started.
    pub fn dispose(&self) {
        if let Some(cancel) = self
            .cancel_login
            .lock()
            .expect("login cancel poisoned")
            .take()
        {
            cancel();
        }
        self.read_generation.fetch_add(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u049a::{ClientOwnerIdentityState, unknown_owner_identity};

    fn status(state: ClientOwnerIdentityState) -> ClientOwnerIdentityStatus {
        let mut status = unknown_owner_identity();
        status.state = state;
        status
    }

    #[test]
    fn verification_need_matches_exact_states() {
        assert!(owner_needs_verification(&status(
            ClientOwnerIdentityState::Expired
        )));
        assert!(owner_needs_verification(&status(
            ClientOwnerIdentityState::Unverified
        )));
        assert!(owner_needs_verification(&status(
            ClientOwnerIdentityState::RelayChanged
        )));
        assert!(!owner_needs_verification(&status(
            ClientOwnerIdentityState::Verified
        )));
        assert!(!owner_needs_verification(&status(
            ClientOwnerIdentityState::RelayUnsupported
        )));
    }

    #[test]
    fn subject_label_uses_tail_after_last_colon() {
        assert_eq!(identity_subject_label("oidc:tenant:abcdef"), "abcdef");
        assert_eq!(identity_subject_label("plain"), "plain");
        assert_eq!(identity_subject_label("oidc:"), "oidc:");
    }

    #[test]
    fn login_copy_matches_phase_and_failure_order() {
        assert_eq!(
            owner_login_line(OwnerLoginPhase::Opening, None, Locale::En),
            "Starting sign-in…"
        );
        assert_eq!(
            owner_login_line(
                OwnerLoginPhase::Failed,
                Some(OwnerLoginFailure::Blocked),
                Locale::En
            ),
            "Cannot open the sign-in window (the browser may have blocked it). Allow pop-ups and try again."
        );
        assert_eq!(
            owner_login_line(OwnerLoginPhase::Verified, None, Locale::En),
            "Sign-in did not finish. Try again."
        );
    }

    #[test]
    fn tooltip_requires_verified_expiry_and_adds_renewal() {
        let mut verified = status(ClientOwnerIdentityState::Verified);
        assert_eq!(
            owner_identity_tooltip(&verified, Locale::En, |time| time.into()),
            None
        );
        verified.expires_at = Some("2026-01-02T03:04:05Z".into());
        assert_eq!(
            owner_identity_tooltip(&verified, Locale::En, |_| "time".into()),
            Some("Valid until time".into())
        );
        verified.renewed = true;
        assert_eq!(
            owner_identity_tooltip(&verified, Locale::En, |_| "time".into()),
            Some(
                "Valid until time · Renewed automatically within the granted authorization.".into()
            )
        );
    }
}
