//! The owner sign-in HTTP surface: the four same-origin routes the browser still posts to.
//!
//! Migration of `host/owner-http-routes.ts`. Share management is the `liveshareShares` Remote, so
//! these routes only begin and redeem the owner's Relay authorization and store the credential it
//! returns. The cordis Connection registry has no Rust counterpart in this crate, so the routes
//! are exposed as handlers over a minimal request model; the host integration registers them at
//! the same paths with the same methods.

use async_trait::async_trait;
use serde_json::{Value, json};

use crate::units::u049d::owner::{
    StoredOwnerCredential, decode_owner_credential, save_owner_credential,
};
use crate::units::u049d::types::{ClaimOutcome, OwnerIdentityStatus};

use super::owner_authorization::{
    OwnerAuthorizationRefusal, OwnerAuthorizations, owner_authorize_url,
};

/// Route the browser posts a Relay-issued credential to.
pub const OWNER_CREDENTIAL_ROUTE: &str = "/api/liveshare.ownerCredential";
/// Route beginning one owner authorization.
pub const OWNER_LOGIN_START_ROUTE: &str = "/api/liveshare.ownerLoginStart";
/// Route redeeming one authorization code.
pub const OWNER_LOGIN_REDEEM_ROUTE: &str = "/api/liveshare.ownerLoginRedeem";
/// Route cancelling one pending authorization.
pub const OWNER_LOGIN_CANCEL_ROUTE: &str = "/api/liveshare.ownerLoginCancel";

/// One owner operation's captured Relay, revision, and host instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerOperation {
    /// Address in force when the operation was captured; absent while the owner has saved none.
    pub relay: Option<String>,
    pub relay_revision: u64,
    pub instance_key: String,
}

/// One response the owner routes produce: a JSON body and its status.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnerHttpResponse {
    pub status: u16,
    pub body: Value,
}

fn json_response(body: Value, status: u16) -> OwnerHttpResponse {
    OwnerHttpResponse { status, body }
}

fn error_response(error: &str, status: u16) -> OwnerHttpResponse {
    json_response(json!({ "error": error }), status)
}

/// Host state the owner sign-in routes read, as one injectable boundary.
///
/// Every method corresponds to one field of the TypeScript `OwnerHttpRouteDeps`; the tunnel
/// methods are the exact `TunnelSupervision` reads the routes make, so the integration adapts
/// its tunnel implementation behind this trait without the routes depending on its unit.
#[async_trait]
pub trait OwnerHttpRouteDeps: Send + Sync {
    /// Capture the Relay, revision, and instance an operation began under.
    fn capture_owner_operation(&self) -> OwnerOperation;
    /// Whether one captured operation still describes this host's Relay and instance.
    fn owner_operation_current(&self, operation: &OwnerOperation) -> bool;
    /// Owner authorizations this host began and is waiting to redeem.
    fn owner_authorizations(&self) -> &OwnerAuthorizations;
    /// Owner credential file, written when the Relay issues a credential.
    fn owner_credential_file(&self) -> &str;
    /// Credential this host holds now.
    fn stored_credential(&self) -> Option<StoredOwnerCredential>;
    /// Replace the credential this host holds.
    fn set_stored_credential(&self, credential: StoredOwnerCredential);
    /// Whether another running host owns the owner state directory.
    fn owner_state_held(&self) -> bool;
    /// Whether this host has been disposed.
    fn disposed(&self) -> bool;

    /// The credential-support verdict this host already read for one Relay, if any.
    fn tunnel_supports_credentials(&self, relay: &str) -> Option<bool>;
    /// Drop the claim fact recorded for one Relay.
    fn tunnel_clear_claim(&self, relay: &str);
    /// Record the claim fact for one Relay.
    fn tunnel_record_claim(&self, relay: &str, claim: &ClaimOutcome);
    /// Ask the Relay whether it binds owner credentials at all.
    async fn probe_relay_credential_support(&self, relay: &str);
    /// Bind this host's existing shares to its verified identity.
    async fn claim_owned_shares(&self, relay: &str, credential: &str) -> Option<ClaimOutcome>;
    /// Re-register every share a refusal left offline, with the credential now in hand.
    fn reregister_offline_shares(&self, relay: &str, credential: &StoredOwnerCredential);
    /// The credential one registration presents for one Relay.
    fn credential_for_relay(&self, relay: &str, credential: &StoredOwnerCredential) -> String;
    /// Compose the owner identity report the answer carries.
    fn owner_identity_status(
        &self,
        relay: &str,
        renewed: bool,
        claim: Option<&ClaimOutcome>,
        effective: &StoredOwnerCredential,
    ) -> OwnerIdentityStatus;
    /// POST one JSON body to one Relay URL and read its JSON answer.
    ///
    /// The integration applies the oracle's 10-second timeout; an unreachable Relay or an
    /// unreadable answer is an error.
    async fn relay_post_json(&self, url: &str, body: Value) -> Result<Value, ()>;
}

/// The owner-facing code for one refused completion.
///
/// The browser shows localized copy per code, so the mapping is stable and narrow: a transaction
/// this host no longer holds reads as expired (finish the attempt again), and a state, origin,
/// Relay, or instance that does not match the transaction reads as a mismatch.
fn owner_login_failure_code(refusal: OwnerAuthorizationRefusal) -> &'static str {
    match refusal {
        OwnerAuthorizationRefusal::OriginMismatch
        | OwnerAuthorizationRefusal::RelayChanged
        | OwnerAuthorizationRefusal::InstanceChanged => "owner-login-mismatch",
        OwnerAuthorizationRefusal::UnknownTransaction | OwnerAuthorizationRefusal::Expired => {
            "owner-login-expired"
        }
    }
}

/// The outcome of storing one credential: the identity status, or the failure code to report.
pub enum StoreOwnerCredentialOutcome {
    Stored(OwnerIdentityStatus),
    Refused(&'static str),
}

/// The four owner sign-in routes over one injected host boundary.
pub struct OwnerHttpRoutes<D> {
    deps: D,
}

impl<D: OwnerHttpRouteDeps> OwnerHttpRoutes<D> {
    pub fn new(deps: D) -> Self {
        Self { deps }
    }

    /// Store one Relay-issued credential and claim this host's existing shares with it.
    ///
    /// Shared by the two ways a credential arrives — posted by the browser, or redeemed here
    /// from an authorization code — so both attribute the same shares the same way. Persistence
    /// is the commit point: later probes and claims use this credential and Relay even if
    /// another operation commits afterwards. A changed operation is refused before persistence,
    /// never rebound to a new Relay.
    ///
    /// Only the host that owns the owner state claims or re-registers: its shares are the ones
    /// the Relay has registered, and a host that does not own the state holds a snapshot those
    /// claims and registrations would answer for.
    pub async fn store_owner_credential(
        &self,
        operation: &OwnerOperation,
        credential: &str,
    ) -> StoreOwnerCredentialOutcome {
        // A credential posted with no address in force belongs to a configuration this host no
        // longer has, so it is refused as the mismatch it is rather than stored against an
        // invented address.
        if !self.deps.owner_operation_current(operation) {
            return StoreOwnerCredentialOutcome::Refused("owner-login-mismatch");
        }
        let Some(relay) = operation.relay.clone() else {
            return StoreOwnerCredentialOutcome::Refused("owner-login-mismatch");
        };
        let held = self.deps.stored_credential();
        let previous = match held.as_ref() {
            Some(held) if held.relay == relay => held.expires_at.clone(),
            _ => None,
        };
        let facts = decode_owner_credential(credential).unwrap_or_default();
        let committed = StoredOwnerCredential {
            relay: relay.clone(),
            credential: credential.to_owned(),
            expires_at: facts.expires_at,
            display_name: facts.display_name,
            subject_id: facts.subject_id,
            avatar_url: facts.avatar_url,
        };
        if save_owner_credential(self.deps.owner_credential_file(), &committed).is_err() {
            return StoreOwnerCredentialOutcome::Refused("owner-credential-unavailable");
        }
        self.deps.set_stored_credential(committed.clone());
        self.deps.tunnel_clear_claim(&relay);
        let owns_state = !self.deps.owner_state_held();
        // A probe asks the Relay about the credential on behalf of the whole state, and the owner
        // actions that read its answer here are refused to a host that does not own that state.
        if owns_state {
            self.deps.probe_relay_credential_support(&relay).await;
        }
        let claim = if owns_state {
            let presented = self.deps.credential_for_relay(&relay, &committed);
            self.deps.claim_owned_shares(&relay, &presented).await
        } else {
            None
        };
        if owns_state {
            // The credential in hand is now the one a registration presents, so every share this
            // host holds for that address that a refusal left offline reaches the Relay again.
            self.deps.reregister_offline_shares(&relay, &committed);
        }
        // A claim may have adopted the horizon the Relay reported for this very token, which
        // replaces the record with an equal one; the status therefore reports whichever record is
        // current for this Relay.
        let held_after_commit = self.deps.stored_credential();
        let effective = match held_after_commit.as_ref() {
            Some(held) if held.credential == committed.credential => held.clone(),
            _ => committed,
        };
        if let Some(claim) = claim.as_ref()
            && !self.deps.disposed()
            && self
                .deps
                .stored_credential()
                .is_some_and(|current| current.credential == effective.credential)
        {
            self.deps.tunnel_record_claim(&relay, claim);
        }
        let renewed = previous.is_none()
            || match effective.expires_at.as_ref() {
                Some(expires_at) => Some(expires_at) > previous.as_ref(),
                None => false,
            };
        StoreOwnerCredentialOutcome::Stored(self.deps.owner_identity_status(
            &relay,
            renewed,
            claim.as_ref(),
            &effective,
        ))
    }

    /// `POST /api/liveshare.ownerCredential`: store one credential the browser posts.
    pub async fn owner_credential_post(&self, input: Option<Value>) -> OwnerHttpResponse {
        let operation = self.deps.capture_owner_operation();
        let credential = input
            .as_ref()
            .and_then(|input| input.get("credential"))
            .and_then(Value::as_str)
            .filter(|credential| !credential.is_empty());
        let Some(credential) = credential else {
            return error_response("invalid-credential", 400);
        };
        let credential = credential.to_owned();
        match self.store_owner_credential(&operation, &credential).await {
            StoreOwnerCredentialOutcome::Stored(status) => {
                json_response(serde_json::to_value(status).unwrap_or(Value::Null), 200)
            }
            StoreOwnerCredentialOutcome::Refused(code) => error_response(
                code,
                if code == "owner-login-mismatch" {
                    403
                } else {
                    500
                },
            ),
        }
    }

    /// `POST /api/liveshare.ownerLoginStart`: begin one owner authorization.
    ///
    /// The owner authorizes this host without the credential ever passing through the browser:
    /// the page begins a transaction here, the Relay signs the owner in on its own origin and
    /// issues a single-use code, and this host redeems that code with the verifier only it
    /// holds.
    pub async fn owner_login_start(&self, origin: Option<&str>) -> OwnerHttpResponse {
        let Some(origin) = origin.filter(|origin| !origin.is_empty()) else {
            return json_response(
                json!({ "error": "owner-login-unavailable", "reason": "origin-required" }),
                400,
            );
        };
        let operation = self.deps.capture_owner_operation();
        // Signing in is signing in at an address: there is nothing to authorize before the owner
        // saves one.
        let Some(relay) = operation.relay.clone() else {
            return json_response(
                json!({ "error": "owner-login-unavailable", "reason": "relay-required" }),
                409,
            );
        };
        // An address whose support answer this host already read needs no second ask, and a host
        // that does not own the state reads that answer rather than prompting the Relay again.
        if !self.deps.owner_state_held() && self.deps.tunnel_supports_credentials(&relay).is_none()
        {
            self.deps.probe_relay_credential_support(&relay).await;
        }
        if !self.deps.owner_operation_current(&operation) {
            return error_response("owner-login-mismatch", 403);
        }
        if self.deps.tunnel_supports_credentials(&relay) == Some(false) {
            return json_response(
                json!({ "error": "owner-login-unavailable", "reason": "relay-upgrade-required" }),
                409,
            );
        }
        let transaction = self.deps.owner_authorizations().begin(
            relay.as_str(),
            operation.instance_key.as_str(),
            origin,
        );
        // The popup posts from the Relay's own origin, which is what the page must compare
        // against; the Owner page's origin stays on this side, bound to the transaction and
        // never published.
        let message_origin = reqwest::Url::parse(&relay)
            .map(|url| url.origin().unicode_serialization())
            .unwrap_or_default();
        let expires_at = chrono::DateTime::from_timestamp_millis(transaction.expires_at)
            .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
            .unwrap_or_default();
        json_response(
            json!({
                "state": transaction.state,
                "expiresAt": expires_at,
                "messageOrigin": message_origin,
                "authorizeUrl": owner_authorize_url(
                    &relay,
                    &transaction.state,
                    &transaction.challenge,
                    &transaction.instance_key,
                    origin,
                ),
            }),
            200,
        )
    }

    /// `POST /api/liveshare.ownerLoginRedeem`: redeem one authorization code.
    pub async fn owner_login_redeem(
        &self,
        input: Option<Value>,
        origin: Option<&str>,
    ) -> OwnerHttpResponse {
        let Some(input) = input.filter(|input| input.is_object()) else {
            return error_response("invalid-json", 400);
        };
        let state = input.get("state").and_then(Value::as_str).unwrap_or("");
        let code = input.get("code").and_then(Value::as_str).unwrap_or("");
        if state.is_empty() || code.is_empty() {
            return error_response("invalid-completion", 400);
        }
        let operation = self.deps.capture_owner_operation();
        // No transaction can have been started without an address, so a completion arriving now
        // is stale.
        let Some(relay) = operation.relay.clone() else {
            return error_response("owner-login-mismatch", 403);
        };
        let outcome = self.deps.owner_authorizations().complete(
            state,
            origin,
            &relay,
            &operation.instance_key,
        );
        let completed = match outcome {
            super::owner_authorization::OwnerAuthorizationOutcome::Completed(completed) => {
                completed
            }
            super::owner_authorization::OwnerAuthorizationOutcome::Refused(refusal) => {
                return error_response(owner_login_failure_code(refusal), 403);
            }
        };
        let answer = self
            .deps
            .relay_post_json(
                &format!("{}/__liveshare/owner-credential", completed.relay),
                json!({
                    "code": code,
                    "code_verifier": completed.verifier,
                    "instanceKey": completed.instance_key,
                }),
            )
            .await;
        let Ok(answer) = answer else {
            // An unreachable Relay leaves the owner unverified; the browser may begin another
            // attempt.
            return error_response("owner-login-failed", 502);
        };
        // The transaction and Relay code are spent; a changed configuration requires a fresh
        // authorization.
        if !self.deps.owner_operation_current(&operation) {
            return error_response("owner-login-mismatch", 403);
        }
        let credential = answer
            .get("credential")
            .and_then(Value::as_str)
            .filter(|credential| !credential.is_empty());
        let Some(credential) = credential else {
            let reason = answer.get("error").and_then(Value::as_str);
            let error = if reason == Some("code-replayed") {
                "owner-login-replayed"
            } else {
                "owner-login-failed"
            };
            let body = match reason {
                Some(reason) => json!({ "error": error, "reason": reason }),
                None => json!({ "error": error }),
            };
            return json_response(body, 502);
        };
        let credential = credential.to_owned();
        // The operation was already checked after the Relay answered, so only a storage failure
        // remains.
        match self.store_owner_credential(&operation, &credential).await {
            StoreOwnerCredentialOutcome::Stored(status) => {
                json_response(serde_json::to_value(status).unwrap_or(Value::Null), 200)
            }
            StoreOwnerCredentialOutcome::Refused(code) => error_response(code, 500),
        }
    }

    /// `POST /api/liveshare.ownerLoginCancel`: drop one pending authorization.
    pub fn owner_login_cancel(&self, input: Option<Value>) -> OwnerHttpResponse {
        let Some(input) = input.filter(|input| input.is_object()) else {
            return error_response("invalid-json", 400);
        };
        let state = input.get("state").and_then(Value::as_str).unwrap_or("");
        if state.is_empty() {
            return error_response("invalid-cancel", 400);
        }
        // Best effort by design: an attempt this host no longer holds is already unredeemable.
        let cancelled = self.deps.owner_authorizations().cancel(state);
        json_response(json!({ "cancelled": cancelled }), 200)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    use crate::units::u049d::types::OwnerIdentityState;

    struct Fixture {
        operation: OwnerOperation,
        authorizations: OwnerAuthorizations,
        credential_file: String,
        stored: Mutex<Option<StoredOwnerCredential>>,
        held: bool,
        supports: Mutex<HashMap<String, Option<bool>>>,
        claims: Mutex<HashMap<String, ClaimOutcome>>,
        relay_answer: Mutex<Option<Value>>,
        relay_fail: bool,
        current: Mutex<bool>,
    }

    impl Fixture {
        fn new(relay: Option<&str>) -> Self {
            let unique = uuid::Uuid::new_v4();
            Self {
                operation: OwnerOperation {
                    relay: relay.map(str::to_owned),
                    relay_revision: 1,
                    instance_key: "instance".into(),
                },
                authorizations: OwnerAuthorizations::new(),
                credential_file: std::env::temp_dir()
                    .join(format!("dsh-owner-credential-test-{unique}.json"))
                    .display()
                    .to_string(),
                stored: Mutex::new(None),
                held: false,
                supports: Mutex::new(HashMap::new()),
                claims: Mutex::new(HashMap::new()),
                relay_answer: Mutex::new(None),
                relay_fail: false,
                current: Mutex::new(true),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_file(&self.credential_file).ok();
        }
    }

    #[async_trait::async_trait]
    impl OwnerHttpRouteDeps for Fixture {
        fn capture_owner_operation(&self) -> OwnerOperation {
            self.operation.clone()
        }
        fn owner_operation_current(&self, _operation: &OwnerOperation) -> bool {
            *self.current.lock().unwrap()
        }
        fn owner_authorizations(&self) -> &OwnerAuthorizations {
            &self.authorizations
        }
        fn owner_credential_file(&self) -> &str {
            &self.credential_file
        }
        fn stored_credential(&self) -> Option<StoredOwnerCredential> {
            self.stored.lock().unwrap().clone()
        }
        fn set_stored_credential(&self, credential: StoredOwnerCredential) {
            *self.stored.lock().unwrap() = Some(credential);
        }
        fn owner_state_held(&self) -> bool {
            self.held
        }
        fn disposed(&self) -> bool {
            false
        }
        fn tunnel_supports_credentials(&self, relay: &str) -> Option<bool> {
            self.supports.lock().unwrap().get(relay).copied().flatten()
        }
        fn tunnel_clear_claim(&self, relay: &str) {
            self.claims.lock().unwrap().remove(relay);
        }
        fn tunnel_record_claim(&self, relay: &str, claim: &ClaimOutcome) {
            self.claims
                .lock()
                .unwrap()
                .insert(relay.to_owned(), claim.clone());
        }
        async fn probe_relay_credential_support(&self, relay: &str) {
            self.supports
                .lock()
                .unwrap()
                .insert(relay.to_owned(), Some(true));
        }
        async fn claim_owned_shares(
            &self,
            _relay: &str,
            _credential: &str,
        ) -> Option<ClaimOutcome> {
            Some(ClaimOutcome {
                claimed: 2,
                skipped: 1,
            })
        }
        fn reregister_offline_shares(&self, _relay: &str, _credential: &StoredOwnerCredential) {}
        fn credential_for_relay(&self, _relay: &str, credential: &StoredOwnerCredential) -> String {
            credential.credential.clone()
        }
        fn owner_identity_status(
            &self,
            relay: &str,
            renewed: bool,
            claim: Option<&ClaimOutcome>,
            effective: &StoredOwnerCredential,
        ) -> OwnerIdentityStatus {
            OwnerIdentityStatus {
                state: OwnerIdentityState::Verified,
                relay: relay.to_owned(),
                display_name: effective.display_name.clone(),
                subject_id: effective.subject_id.clone(),
                avatar_url: effective.avatar_url.clone(),
                expires_at: effective.expires_at.clone(),
                renewed: if renewed { Some(true) } else { None },
                claim: claim.cloned(),
            }
        }
        async fn relay_post_json(&self, _url: &str, _body: Value) -> Result<Value, ()> {
            if self.relay_fail {
                return Err(());
            }
            self.relay_answer.lock().unwrap().clone().ok_or(())
        }
    }

    #[tokio::test]
    async fn credential_posts_require_a_nonempty_credential() {
        let routes = OwnerHttpRoutes::new(Fixture::new(Some("https://relay.example")));
        let response = routes.owner_credential_post(Some(json!({}))).await;
        assert_eq!(response.status, 400);
        assert_eq!(response.body["error"], "invalid-credential");
        let response = routes
            .owner_credential_post(Some(json!("not a record")))
            .await;
        assert_eq!(response.status, 400);
    }

    #[tokio::test]
    async fn a_stored_credential_reports_the_identity_status() {
        let routes = OwnerHttpRoutes::new(Fixture::new(Some("https://relay.example")));
        let response = routes
            .owner_credential_post(Some(json!({ "credential": "signed-credential" })))
            .await;
        assert_eq!(response.status, 200);
        assert_eq!(response.body["state"], "verified");
        assert_eq!(response.body["relay"], "https://relay.example");
        assert_eq!(response.body["claim"]["claimed"], 2);
        assert_eq!(response.body["renewed"], true);
        assert_eq!(
            routes.deps.stored_credential().unwrap().credential,
            "signed-credential"
        );
    }

    #[tokio::test]
    async fn a_changed_operation_is_refused_before_persistence() {
        let fixture = Fixture::new(Some("https://relay.example"));
        *fixture.current.lock().unwrap() = false;
        let routes = OwnerHttpRoutes::new(fixture);
        let response = routes
            .owner_credential_post(Some(json!({ "credential": "signed-credential" })))
            .await;
        assert_eq!(response.status, 403);
        assert_eq!(response.body["error"], "owner-login-mismatch");
        assert!(routes.deps.stored_credential().is_none());
    }

    #[tokio::test]
    async fn login_start_requires_an_origin_and_a_relay() {
        let routes = OwnerHttpRoutes::new(Fixture::new(Some("https://relay.example")));
        let response = routes.owner_login_start(None).await;
        assert_eq!(response.status, 400);
        assert_eq!(response.body["reason"], "origin-required");

        let routes = OwnerHttpRoutes::new(Fixture::new(None));
        let response = routes.owner_login_start(Some("https://app.example")).await;
        assert_eq!(response.status, 409);
        assert_eq!(response.body["reason"], "relay-required");
    }

    #[tokio::test]
    async fn login_start_begins_a_transaction_against_the_relay_origin() {
        let routes = OwnerHttpRoutes::new(Fixture::new(Some("https://relay.example")));
        let response = routes.owner_login_start(Some("https://app.example")).await;
        assert_eq!(response.status, 200);
        assert!(
            response.body["state"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
        assert_eq!(response.body["messageOrigin"], "https://relay.example");
        let authorize_url = response.body["authorizeUrl"].as_str().unwrap();
        assert!(authorize_url.starts_with("https://relay.example/__liveshare/owner-authorize?"));
        assert!(response.body["expiresAt"].as_str().unwrap().ends_with('Z'));
    }

    #[tokio::test]
    async fn login_redeem_completes_the_round_trip() {
        let fixture = Fixture::new(Some("https://relay.example"));
        *fixture.relay_answer.lock().unwrap() = Some(json!({ "credential": "minted-credential" }));
        let routes = OwnerHttpRoutes::new(fixture);
        let started = routes.owner_login_start(Some("https://app.example")).await;
        let state = started.body["state"].as_str().unwrap().to_owned();
        let response = routes
            .owner_login_redeem(
                Some(json!({ "state": state, "code": "relay-code" })),
                Some("https://app.example"),
            )
            .await;
        assert_eq!(response.status, 200);
        assert_eq!(
            routes.deps.stored_credential().unwrap().credential,
            "minted-credential"
        );
    }

    #[tokio::test]
    async fn login_redeem_maps_relay_failures() {
        let fixture = Fixture::new(Some("https://relay.example"));
        *fixture.relay_answer.lock().unwrap() = Some(json!({ "error": "code-replayed" }));
        let routes = OwnerHttpRoutes::new(fixture);
        let started = routes.owner_login_start(Some("https://app.example")).await;
        let state = started.body["state"].as_str().unwrap().to_owned();
        let response = routes
            .owner_login_redeem(
                Some(json!({ "state": state, "code": "spent-code" })),
                Some("https://app.example"),
            )
            .await;
        assert_eq!(response.status, 502);
        assert_eq!(response.body["error"], "owner-login-replayed");
        assert_eq!(response.body["reason"], "code-replayed");
    }

    #[tokio::test]
    async fn login_redeem_refuses_a_mismatched_origin() {
        let fixture = Fixture::new(Some("https://relay.example"));
        *fixture.relay_answer.lock().unwrap() = Some(json!({ "credential": "minted" }));
        let routes = OwnerHttpRoutes::new(fixture);
        let started = routes.owner_login_start(Some("https://app.example")).await;
        let state = started.body["state"].as_str().unwrap().to_owned();
        let response = routes
            .owner_login_redeem(
                Some(json!({ "state": state, "code": "relay-code" })),
                Some("https://evil.example"),
            )
            .await;
        assert_eq!(response.status, 403);
        assert_eq!(response.body["error"], "owner-login-mismatch");
    }

    #[tokio::test]
    async fn login_cancel_is_best_effort() {
        let routes = OwnerHttpRoutes::new(Fixture::new(Some("https://relay.example")));
        let response = routes.owner_login_cancel(Some(json!({})));
        assert_eq!(response.status, 400);
        assert_eq!(response.body["error"], "invalid-cancel");
        let response = routes.owner_login_cancel(Some(json!({ "state": "unknown" })));
        assert_eq!(response.status, 200);
        assert_eq!(response.body["cancelled"], false);
        let started = routes.owner_login_start(Some("https://app.example")).await;
        let state = started.body["state"].as_str().unwrap().to_owned();
        let response = routes.owner_login_cancel(Some(json!({ "state": state })));
        assert_eq!(response.body["cancelled"], true);
    }
}
