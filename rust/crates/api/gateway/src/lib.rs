//! Typert Remote protocol foundation for `packages/api/gateway`.
//!
//! The modules outside `units` port the carrier-independent wire contracts of
//! the TypeScript Gateway and Connection RPC: unary envelopes and correlation
//! ids, structured Remote failures, the `/api/remote.mux` stream protocol, the
//! forwarded-event frames, resource resolution for access decisions, and the
//! admission seams a Host carrier plugs into. Application controllers attach
//! through the [`TypertGateway`] facade.

// `RemoteError` is the carrier-safe failure value itself; boxing it would only
// add an allocation to every refusal path.
#![allow(clippy::result_large_err)]

pub mod access;
pub mod admission;
pub mod config;
pub mod error;
pub mod events;
pub mod gateway;
pub mod ids;
pub mod json;
pub mod signal;
pub mod stream;
pub mod unary;
pub mod units;

pub use access::{RemoteAccessResource, call_resources, event_resources};
pub use admission::{
    AccessDecision, AdmissionCarrier, AdmissionRejection, AdmissionRequest, Interactions,
    OwnerOnlyAccess, PeerScope, Principal, RemoteAccessPolicy, RemoteAdmission,
};
pub use config::{GatewayConfig, WebsocketCompression};
pub use error::{GatewayErrorCode, RemoteError, RemoteFailure};
pub use gateway::{
    InvokeRemoteRequest, MethodRegistration, RemoteItemStream, RemoteMethod, RemoteReply,
    RemoteUplinkWindow, TypertGateway, dispatch_unary,
};
pub use ids::{PeerId, RemoteEventAgentId, RemoteEventClientId, RemoteEventId, RpcId, StreamId};
pub use signal::AbortSignal;
