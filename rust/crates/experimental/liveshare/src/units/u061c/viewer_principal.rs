//! Caller identity of one share reader on this owner host.
//!
//! Behavior port of `host/viewer-principal.ts`. Every Remote call a reader makes through
//! a share speaks for a peer whose principal is this value, so the gateway, the
//! `share-viewer` remote access policy, and the durable `user-rpc` message source all
//! name the reader the same way. The value is persisted in Session logs through
//! `source.principal`, so it carries only the share and the Relay-asserted identity: the
//! triple plus an optional display name for attribution; no credential or avatar.

use dsh_experimental_liveshare_protocol::units::u083a::{
    IdentityTriple, ShareRpcActor, identity_key_of,
};

/// Principal kind discriminant every share-viewer principal carries.
pub const SHARE_VIEWER_KIND: &str = "share-viewer";

/// Relay-asserted reader identity, narrowed to what may persist: the identity triple and
/// its display name. The credential and avatar a Relay actor may carry are authority and
/// presentation transport, never attribution data, so they are not copied here.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareViewerActor {
    pub provider_id: String,
    pub tenant_id: String,
    pub subject_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// One reader of one share, identified by the share and the Relay-asserted identity triple.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareViewerPrincipal {
    /// Always `share-viewer`; the discriminant the peer and message source match on.
    pub kind: String,
    /// Share the reader's calls arrive through.
    pub share_id: String,
    /// Relay-asserted reader identity; the display name is attribution data, not authority.
    pub actor: ShareViewerActor,
}

/// Build the principal one reader's calls speak for.
///
/// The identity fields are copied one by one, so a Relay actor that also carries
/// credential or avatar fields contributes only the identity and its display name to the
/// persisted value.
pub fn share_viewer_principal(share_id: &str, actor: &ShareRpcActor) -> ShareViewerPrincipal {
    ShareViewerPrincipal {
        kind: SHARE_VIEWER_KIND.to_owned(),
        share_id: share_id.to_owned(),
        actor: ShareViewerActor {
            provider_id: actor.provider_id.clone(),
            tenant_id: actor.tenant_id.clone(),
            subject_id: actor.subject_id.clone(),
            display_name: actor.display_name.clone(),
        },
    }
}

/// The share reader one principal names, when it names one.
///
/// The oracle reads a `Principal` union whose other kinds belong to the Typert protocol;
/// the native port takes the kind discriminant plus the value, so any caller with a
/// typed principal union can ask the same question.
pub fn share_viewer_of(
    kind: &str,
    principal: ShareViewerPrincipal,
) -> Option<ShareViewerPrincipal> {
    (kind == SHARE_VIEWER_KIND).then_some(principal)
}

fn actor_triple(actor: &ShareViewerActor) -> IdentityTriple {
    IdentityTriple {
        provider_id: actor.provider_id.clone(),
        tenant_id: actor.tenant_id.clone(),
        subject_id: actor.subject_id.clone(),
    }
}

fn rpc_actor_triple(actor: &ShareRpcActor) -> IdentityTriple {
    IdentityTriple {
        provider_id: actor.provider_id.clone(),
        tenant_id: actor.tenant_id.clone(),
        subject_id: actor.subject_id.clone(),
    }
}

/// Whether one principal is the given reader of the given share.
///
/// Readers compare by their whole identity key: the same subject id issued by two
/// providers, or in two tenants, is two readers.
pub fn is_share_viewer(
    principal: &ShareViewerPrincipal,
    share_id: &str,
    actor: &ShareRpcActor,
) -> bool {
    principal.share_id == share_id
        && identity_key_of(&actor_triple(&principal.actor))
            == identity_key_of(&rpc_actor_triple(actor))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actor() -> ShareRpcActor {
        ShareRpcActor {
            provider_id: "github".to_owned(),
            tenant_id: "default".to_owned(),
            subject_id: "subject-1".to_owned(),
            display_name: Some("A Reader".to_owned()),
            credential: Some("must-not-persist".to_owned()),
        }
    }

    #[test]
    fn the_principal_carries_identity_and_display_name_only() {
        let principal = share_viewer_principal("share-1", &actor());
        assert_eq!(principal.kind, "share-viewer");
        assert_eq!(principal.share_id, "share-1");
        assert_eq!(principal.actor.subject_id, "subject-1");
        assert_eq!(principal.actor.display_name.as_deref(), Some("A Reader"));
        let serialized = serde_json::to_value(&principal).unwrap();
        assert!(serialized.get("actor").unwrap().get("credential").is_none());
        assert!(serialized.get("actor").unwrap().get("avatarUrl").is_none());
    }

    #[test]
    fn readers_compare_by_their_whole_identity_key() {
        let principal = share_viewer_principal("share-1", &actor());
        assert!(is_share_viewer(&principal, "share-1", &actor()));
        assert!(!is_share_viewer(&principal, "share-2", &actor()));
        let mut other_tenant = actor();
        other_tenant.tenant_id = "other".to_owned();
        assert!(!is_share_viewer(&principal, "share-1", &other_tenant));
        let mut other_provider = actor();
        other_provider.provider_id = "loopback".to_owned();
        assert!(!is_share_viewer(&principal, "share-1", &other_provider));
    }

    #[test]
    fn only_share_viewer_kinds_read_as_share_viewers() {
        let principal = share_viewer_principal("share-1", &actor());
        assert!(share_viewer_of("share-viewer", principal.clone()).is_some());
        assert!(share_viewer_of("owner", principal).is_none());
    }
}
