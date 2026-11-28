//! Conditions one viewer read can end in, and whether the reader may ask again.

use serde::{Deserialize, Serialize};

/// One condition a viewer read can end in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ViewerState {
    /// The link names no share: it was never valid, or the owner deleted it.
    #[serde(rename = "share-not-found")]
    ShareNotFound,
    /// The owner stopped the share, which ends every viewer's access to it.
    #[serde(rename = "share-stopped")]
    ShareStopped,
    /// The share's own deadline passed.
    #[serde(rename = "share-expired")]
    ShareExpired,
    /// No live owner gateway holds the share's route, or one stopped answering a held read.
    #[serde(rename = "owner-offline")]
    OwnerOffline,
    /// The reader's sign-in expired, so the Relay cannot say who is asking.
    #[serde(rename = "sign-in-expired")]
    SignInExpired,
    /// The reader is signed in and admitted to the deployment, but this share does not admit it.
    #[serde(rename = "access-denied")]
    AccessDenied,
    /// The viewer page could not reach the Relay at all: the request never arrived.
    #[serde(rename = "relay-unreachable")]
    RelayUnreachable,
}

/// Whether the page may ask again, or the answer is the peer's verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewerStateReach {
    Retryable,
    Terminal,
}

impl ViewerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ShareNotFound => "share-not-found",
            Self::ShareStopped => "share-stopped",
            Self::ShareExpired => "share-expired",
            Self::OwnerOffline => "owner-offline",
            Self::SignInExpired => "sign-in-expired",
            Self::AccessDenied => "access-denied",
            Self::RelayUnreachable => "relay-unreachable",
        }
    }

    /// Whether this condition is retryable. This table is intentionally total:
    /// a new protocol condition cannot compile without an explicit reach decision.
    pub fn reach(self) -> ViewerStateReach {
        match self {
            Self::OwnerOffline | Self::RelayUnreachable => ViewerStateReach::Retryable,
            Self::ShareNotFound
            | Self::ShareStopped
            | Self::ShareExpired
            | Self::SignInExpired
            | Self::AccessDenied => ViewerStateReach::Terminal,
        }
    }
}
