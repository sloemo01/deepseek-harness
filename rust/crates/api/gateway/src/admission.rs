//! Peer identity, admission, and access-decision seams.
//!
//! A Host carrier admits each unary request or WebSocket upgrade as one
//! [`PeerScope`] through a [`RemoteAdmission`] provider (token cookies, remote
//! pairing, in-process callers). The Gateway consults a [`RemoteAccessPolicy`]
//! only for non-owner principals, after resolving the touched resources.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::Arc;

use crate::access::RemoteAccessResource;
use crate::error::{GatewayErrorCode, RemoteError};
use crate::ids::PeerId;
use crate::signal::AbortSignal;

/// One caller identity; only the authorization layer reads it.
#[derive(Clone, Debug, PartialEq)]
pub enum Principal {
    /// The local user who owns this Host.
    Owner,
    /// A driver-declared identity: a unique `kind` and credential-free JSON fields.
    Other {
        kind: String,
        fields: Map<String, Value>,
    },
}

impl Principal {
    /// The discriminating `kind`.
    pub fn kind(&self) -> &str {
        match self {
            Principal::Owner => "owner",
            Principal::Other { kind, .. } => kind,
        }
    }

    /// Whether this is the Host owner.
    pub fn is_owner(&self) -> bool {
        matches!(self, Principal::Owner)
    }

    /// The JSON value persisted on durable output.
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert("kind".to_owned(), Value::String(self.kind().to_owned()));
        if let Principal::Other { fields, .. } = self {
            for (key, value) in fields {
                if key != "kind" {
                    out.insert(key.clone(), value.clone());
                }
            }
        }
        Value::Object(out)
    }

    /// Parse a persisted principal value.
    pub fn from_value(value: &Value) -> Option<Self> {
        let fields = value.as_object()?;
        let kind = fields.get("kind")?.as_str()?;
        if kind == "owner" {
            return (fields.len() == 1).then_some(Principal::Owner);
        }
        let mut rest = fields.clone();
        rest.remove("kind");
        Some(Principal::Other {
            kind: kind.to_owned(),
            fields: rest,
        })
    }
}

/// Whether a Peer may open a forwarded-event stream; grants no business permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Interactions {
    Answer,
    None,
}

impl Interactions {
    /// Parse the `interactions=answer|none` query value.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "answer" => Some(Interactions::Answer),
            "none" => Some(Interactions::None),
            _ => None,
        }
    }
}

#[derive(Debug)]
struct PeerInner {
    id: PeerId,
    principal: Principal,
    interactions: Interactions,
    signal: AbortSignal,
}

/// One Peer's session on this Host. Clones share identity and lifetime; the
/// creator disposes it, which aborts [`PeerScope::signal`] and ends every
/// stream speaking for it.
#[derive(Clone, Debug)]
pub struct PeerScope(Arc<PeerInner>);

impl PeerScope {
    /// Create a Peer with a principal fixed by in-process Host code.
    pub fn new(id: PeerId, principal: Principal, interactions: Interactions) -> Self {
        Self(Arc::new(PeerInner {
            id,
            principal,
            interactions,
            signal: AbortSignal::new(),
        }))
    }

    /// The local owner with a fresh id.
    pub fn owner(interactions: Interactions) -> Self {
        Self::new(PeerId::mint(), Principal::Owner, interactions)
    }

    pub fn id(&self) -> &PeerId {
        &self.0.id
    }

    pub fn principal(&self) -> &Principal {
        &self.0.principal
    }

    pub fn interactions(&self) -> Interactions {
        self.0.interactions
    }

    /// Aborted once the Peer is disposed.
    pub fn signal(&self) -> &AbortSignal {
        &self.0.signal
    }

    pub fn is_disposed(&self) -> bool {
        self.0.signal.is_aborted()
    }

    /// Dispose the Peer; idempotent.
    pub fn dispose(&self) {
        self.0.signal.abort(None);
    }

    /// Whether both handles name the same Peer session.
    pub fn same(&self, other: &PeerScope) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Refuse a call whose Peer has been disposed.
pub fn assert_peer_live(peer: &PeerScope, endpoint: &str) -> Result<(), RemoteError> {
    if peer.is_disposed() {
        return Err(RemoteError::gateway(
            GatewayErrorCode::PeerDisposed,
            endpoint,
            "the calling Peer has been disposed",
            None,
        ));
    }
    Ok(())
}

/// Refuse a forwarded-event endpoint to a Peer without `interactions=answer`.
pub fn require_interactions(peer: &PeerScope, endpoint: &str) -> Result<(), RemoteError> {
    if peer.interactions() != Interactions::Answer {
        return Err(RemoteError::gateway(
            GatewayErrorCode::InteractionsForbidden,
            endpoint,
            "forwarded Remote events require interactions=answer",
            None,
        ));
    }
    Ok(())
}

/// Which carrier asks for admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionCarrier {
    /// A buffered `POST /api/...` or exact Fetch request.
    Unary,
    /// The `/api/remote.mux` WebSocket upgrade.
    Upgrade,
}

/// The request facts an admission provider reads.
#[derive(Clone, Debug)]
pub struct AdmissionRequest {
    pub carrier: AdmissionCarrier,
    pub method: String,
    /// Path and query as received.
    pub target: String,
    /// Header names lowercased, in arrival order.
    pub headers: Vec<(String, String)>,
}

impl AdmissionRequest {
    /// Every value of one header.
    pub fn header_values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.headers
            .iter()
            .filter(move |(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// An HTTP refusal the carrier sends instead of dispatching.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmissionRejection {
    pub status: u16,
    pub body: String,
}

impl AdmissionRejection {
    pub fn unauthorized() -> Self {
        Self {
            status: 401,
            body: "unauthorized".to_owned(),
        }
    }

    pub fn forbidden() -> Self {
        Self {
            status: 403,
            body: "forbidden".to_owned(),
        }
    }

    /// A second mux socket for a Peer limited to one.
    pub fn conflict() -> Self {
        Self {
            status: 409,
            body: "conflict".to_owned(),
        }
    }
}

/// Service Definition for authenticating one carrier request into a Peer.
#[async_trait]
pub trait RemoteAdmission: Send + Sync {
    /// Admit the request as a Peer or refuse it before dispatch.
    async fn admit(&self, request: &AdmissionRequest) -> Result<PeerScope, AdmissionRejection>;
}

/// Answer of a [`RemoteAccessPolicy`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessDecision {
    Allow,
    Deny { reason: String },
}

/// One access question: may `principal` take `action` on every listed resource.
#[derive(Clone, Debug)]
pub struct AccessRequest<'a> {
    pub principal: &'a Principal,
    /// `<namespace>/<method>` or `event:<name>`.
    pub action: &'a str,
    pub resources: &'a [RemoteAccessResource],
    /// Validated named arguments of a concrete call; absent for events.
    pub args: Option<&'a Map<String, Value>>,
}

/// Service Definition for non-owner access decisions.
pub trait RemoteAccessPolicy: Send + Sync {
    fn decide(&self, request: &AccessRequest<'_>) -> AccessDecision;
}

/// Policy that allows the owner and denies every other principal.
#[derive(Clone, Copy, Debug, Default)]
pub struct OwnerOnlyAccess;

impl RemoteAccessPolicy for OwnerOnlyAccess {
    fn decide(&self, request: &AccessRequest<'_>) -> AccessDecision {
        if request.principal.is_owner() {
            AccessDecision::Allow
        } else {
            AccessDecision::Deny {
                reason: "no-binding".to_owned(),
            }
        }
    }
}

/// Decide a call for a non-owner Peer: invalid resources deny with
/// `resource-invalid`; a denial becomes `remote-access/denied`. The owner is
/// never asked, matching the Gateway.
pub fn authorize_call(
    policy: &dyn RemoteAccessPolicy,
    peer: &PeerScope,
    endpoint: &str,
    resources: Option<&[RemoteAccessResource]>,
    args: &Map<String, Value>,
) -> Result<(), RemoteError> {
    if peer.principal().is_owner() {
        return Ok(());
    }
    let decision = match resources {
        None => AccessDecision::Deny {
            reason: "resource-invalid".to_owned(),
        },
        Some(resources) => policy.decide(&AccessRequest {
            principal: peer.principal(),
            action: endpoint,
            resources,
            args: Some(args),
        }),
    };
    match decision {
        AccessDecision::Allow => Ok(()),
        AccessDecision::Deny { reason } => Err(RemoteError::access_denied(endpoint, &reason)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposed_and_non_answer_peers_are_refused() {
        let peer = PeerScope::owner(Interactions::None);
        assert_eq!(
            require_interactions(&peer, "$events").unwrap_err().code,
            "gateway/interactions-forbidden"
        );
        peer.dispose();
        assert_eq!(
            assert_peer_live(&peer, "a/b").unwrap_err().code,
            "gateway/peer-disposed"
        );
    }

    #[test]
    fn non_owner_calls_consult_policy() {
        let guest = PeerScope::new(
            PeerId::mint(),
            Principal::Other {
                kind: "remote".into(),
                fields: Map::new(),
            },
            Interactions::Answer,
        );
        let denied =
            authorize_call(&OwnerOnlyAccess, &guest, "a/b", None, &Map::new()).unwrap_err();
        assert_eq!(
            denied.message,
            "remote access: a/b: access denied (resource-invalid)"
        );
        assert_eq!(denied.details["reason"], "resource-invalid");
        let owner = PeerScope::owner(Interactions::Answer);
        authorize_call(&OwnerOnlyAccess, &owner, "a/b", None, &Map::new()).unwrap();
    }
}
