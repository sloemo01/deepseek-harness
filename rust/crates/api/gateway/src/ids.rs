//! Opaque cross-boundary identities carried by Remote envelopes and frames.

use serde::{Deserialize, Serialize};
use std::fmt;

macro_rules! branded_id {
    ($(#[$meta:meta])* $name:ident, nonempty = $nonempty:expr) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// Brand one wire string after boundary validation.
            pub fn parse(value: &str) -> Option<Self> {
                (!$nonempty || !value.is_empty()).then(|| Self(value.to_owned()))
            }

            /// Brand a string the caller already validated.
            pub fn new_unchecked(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            /// The wire string.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

branded_id!(
    /// Correlation id minted by a unary caller and echoed verbatim by the responder.
    RpcId,
    nonempty = false
);
branded_id!(
    /// Client-chosen id of one logical stream on a `/api/remote.mux` socket.
    StreamId,
    nonempty = true
);
branded_id!(
    /// Identity of one active Client Remote Event generation.
    RemoteEventClientId,
    nonempty = true
);
branded_id!(
    /// Correlation id of one pending Host-to-Client Remote Event.
    RemoteEventId,
    nonempty = true
);
branded_id!(
    /// Agent identity carried by one scoped Remote Event.
    RemoteEventAgentId,
    nonempty = true
);
branded_id!(
    /// Identity of one Peer session on this Host.
    PeerId,
    nonempty = true
);

impl RpcId {
    /// Echoed when a rejected request envelope carries no string `rpcId`.
    pub fn invalid_request() -> Self {
        Self("invalid-request".to_owned())
    }
}

impl RemoteEventClientId {
    /// Mint a fresh random generation id, as `randomUUID()` does.
    pub fn mint() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }
}

impl RemoteEventId {
    /// Mint a fresh random event correlation id, as `randomUUID()` does.
    pub fn mint() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }
}

impl PeerId {
    /// Mint a fresh random Peer id.
    pub fn mint() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonempty_ids_reject_empty_strings() {
        assert!(StreamId::parse("").is_none());
        assert!(RemoteEventId::parse("").is_none());
        assert_eq!(RpcId::parse("").unwrap().as_str(), "");
        assert_eq!(
            serde_json::to_string(&RpcId::invalid_request()).unwrap(),
            "\"invalid-request\""
        );
    }
}
