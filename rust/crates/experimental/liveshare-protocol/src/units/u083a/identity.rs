//! Identity triples, canonical ACL keys, and deterministic loopback identity providers.

use serde::{Deserialize, Serialize};

/// Tenant id recorded for a provider that issues no tenant of its own.
pub const IDENTITY_TENANT_PLACEHOLDER: &str = "default";

/// Provider, tenant, and subject triple that identifies one person across providers.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityTriple {
    /// Identity provider that owns the subject.
    pub provider_id: String,
    /// Provider tenant that contains the subject.
    pub tenant_id: String,
    /// Provider-scoped subject id.
    pub subject_id: String,
}

/// Provider-neutral viewer identity resolved by a Relay.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityActor {
    #[serde(flatten)]
    pub identity: IdentityTriple,
    /// Display name the provider published. Presentation only: authorization uses the triple.
    pub display_name: String,
    /// Provider-issued avatar URL, when the provider publishes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

impl IdentityActor {
    pub fn triple(&self) -> IdentityTriple {
        self.identity.clone()
    }
}

/// Inputs an identity provider uses to construct its authorization redirect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityAuthorizationRequest {
    /// Relay callback the provider must return to.
    pub redirect_uri: String,
    /// Opaque Relay state that must be echoed unchanged.
    pub state: String,
    /// Optional subject or login hint selected by the Relay.
    pub login_hint: Option<String>,
}

/// Inputs an identity provider uses to resolve an authorization callback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityExchangeRequest {
    /// Authorization code returned to the callback.
    pub code: String,
    /// Relay callback used in the authorization request.
    pub redirect_uri: String,
}

/// OAuth-like identity provider seam used by a Relay deployment.
#[dsh_prelude::async_trait]
pub trait IdentityProvider: Send + Sync {
    /// Provider id stored in every identity triple it issues.
    fn id(&self) -> &str;
    /// Scopes the Relay should request, in provider order.
    fn scopes(&self) -> &[String] {
        &[]
    }
    /// Build the provider authorization URL for one Relay callback.
    fn authorization_url(&self, request: &IdentityAuthorizationRequest) -> Result<String, String>;
    /// Resolve one authorization callback code into a provider-neutral actor.
    async fn exchange(&self, request: &IdentityExchangeRequest) -> Result<IdentityActor, String>;
}

fn is_uri_unescaped(byte: u8) -> bool {
    matches!(byte, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')')
}

/// JavaScript `encodeURIComponent` semantics over Rust UTF-8 text.
pub fn encode_uri_component(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        if is_uri_unescaped(*byte) {
            encoded.push(char::from(*byte));
        } else {
            encoded.push('%');
            encoded.push_str(&format!("{byte:02X}"));
        }
    }
    encoded
}

/// JavaScript `decodeURIComponent` semantics: malformed escapes and invalid UTF-8 fail.
pub fn decode_uri_component(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'%' {
            decoded.push(bytes[at]);
            at += 1;
            continue;
        }
        if at + 2 >= bytes.len() {
            return None;
        }
        let hi = (bytes[at + 1] as char).to_digit(16)?;
        let lo = (bytes[at + 2] as char).to_digit(16)?;
        decoded.push(((hi << 4) | lo) as u8);
        at += 3;
    }
    String::from_utf8(decoded).ok()
}

/// Build the canonical identity key stored in share ACLs.
pub fn identity_key_of(identity: &IdentityTriple) -> String {
    [
        encode_uri_component(&identity.provider_id),
        encode_uri_component(&identity.tenant_id),
        encode_uri_component(&identity.subject_id),
    ]
    .join(":")
}

/// Parse a canonical identity key created by [`identity_key_of`].
pub fn identity_from_key(key: &str) -> Option<IdentityTriple> {
    let parts: Vec<&str> = key.split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let provider_id = decode_uri_component(parts[0])?;
    let tenant_id = decode_uri_component(parts[1])?;
    let subject_id = decode_uri_component(parts[2])?;
    if provider_id.is_empty() || tenant_id.is_empty() || subject_id.is_empty() {
        return None;
    }
    Some(IdentityTriple {
        provider_id,
        tenant_id,
        subject_id,
    })
}

/// Normalize one adapter-produced identity before Relay state stores it.
pub fn normalize_identity(
    mut identity: IdentityTriple,
    tenant_fallback: &str,
) -> Option<IdentityTriple> {
    if identity.provider_id.is_empty() || identity.subject_id.is_empty() {
        return None;
    }
    if !identity.tenant_id.is_empty() {
        return Some(identity);
    }
    if tenant_fallback.is_empty() {
        return None;
    }
    identity.tenant_id = tenant_fallback.to_owned();
    Some(identity)
}

/// Validate one adapter-produced identity whose provider must issue a tenant id.
pub fn require_identity_tenant(identity: IdentityTriple) -> Option<IdentityTriple> {
    (!identity.provider_id.is_empty()
        && !identity.tenant_id.is_empty()
        && !identity.subject_id.is_empty())
    .then_some(identity)
}

/// One fixed local identity used by tests and loopback demos.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockIdentityPersona {
    pub id: String,
    pub tenant_id: Option<String>,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
}

impl MockIdentityPersona {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            tenant_id: None,
            display_name: None,
            avatar_url: None,
        }
    }
}

/// Deterministic provider for tests and loopback demos; it is not an authentication boundary.
pub struct MockIdentityProvider {
    id: String,
    personas: Vec<MockIdentityPersona>,
    scopes: Vec<String>,
}

impl MockIdentityProvider {
    pub fn new(id: impl Into<String>, personas: Vec<MockIdentityPersona>) -> Result<Self, String> {
        let id = id.into();
        if id.is_empty() {
            return Err("mock identity provider id must not be empty".to_owned());
        }
        if personas.is_empty() {
            return Err("mock identity provider requires at least one persona".to_owned());
        }
        Ok(Self {
            id,
            personas,
            scopes: Vec::new(),
        })
    }

    fn append_query(url: &str, key: &str, value: &str) -> String {
        let (base, fragment) = match url.split_once('#') {
            Some((base, fragment)) => (base, Some(fragment)),
            None => (url, None),
        };
        let separator = if base.contains('?') { '&' } else { '?' };
        let mut result = format!(
            "{base}{separator}{}={}",
            encode_uri_component(key),
            encode_uri_component(value)
        );
        if let Some(fragment) = fragment {
            result.push('#');
            result.push_str(fragment);
        }
        result
    }
}

#[dsh_prelude::async_trait]
impl IdentityProvider for MockIdentityProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn scopes(&self) -> &[String] {
        &self.scopes
    }

    fn authorization_url(&self, request: &IdentityAuthorizationRequest) -> Result<String, String> {
        let selected = request
            .login_hint
            .as_deref()
            .or_else(|| self.personas.first().map(|persona| persona.id.as_str()))
            .ok_or_else(|| "mock identity provider has no selectable persona".to_owned())?;
        let with_code = Self::append_query(&request.redirect_uri, "code", selected);
        Ok(Self::append_query(&with_code, "state", &request.state))
    }

    async fn exchange(&self, request: &IdentityExchangeRequest) -> Result<IdentityActor, String> {
        let persona = self
            .personas
            .iter()
            .find(|candidate| candidate.id == request.code)
            .ok_or_else(|| "mock identity callback code is unknown".to_owned())?;
        let identity = normalize_identity(
            IdentityTriple {
                provider_id: self.id.clone(),
                tenant_id: persona
                    .tenant_id
                    .clone()
                    .unwrap_or_else(|| "mock".to_owned()),
                subject_id: persona.id.clone(),
            },
            "mock",
        )
        .ok_or_else(|| "mock identity persona id must not be empty".to_owned())?;
        Ok(IdentityActor {
            identity,
            display_name: persona
                .display_name
                .clone()
                .unwrap_or_else(|| persona.id.clone()),
            avatar_url: persona.avatar_url.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_identity_keys_round_trip_unicode_and_reserved_characters() {
        let identity = IdentityTriple {
            provider_id: "provider/with:unicode-雪".into(),
            tenant_id: "tenant?&=x".into(),
            subject_id: "subject#%".into(),
        };
        let key = identity_key_of(&identity);
        assert_eq!(identity_from_key(&key), Some(identity));
    }

    #[test]
    fn malformed_keys_and_empty_segments_are_rejected() {
        assert_eq!(identity_from_key("a:b"), None);
        assert_eq!(identity_from_key("a:b:c:d"), None);
        assert_eq!(identity_from_key(":b:c"), None);
        assert_eq!(identity_from_key("a:%ZZ:c"), None);
    }

    #[test]
    fn normalization_fills_only_missing_tenant() {
        let identity = IdentityTriple {
            provider_id: "p".into(),
            tenant_id: String::new(),
            subject_id: "s".into(),
        };
        assert_eq!(
            normalize_identity(identity.clone(), "default")
                .unwrap()
                .tenant_id,
            "default"
        );
        assert_eq!(normalize_identity(identity, "").map(|_| ()), None);
    }
}
