//! Tunnel frame protocol between the page and the worker host, ported from
//! `packages/experimental/webworker-runtime/src/transport/frames.ts`.
//!
//! Frames cross `postMessage` in the oracle; in the native port they cross an
//! in-process channel, serialized identically so the wire protocol is
//! preserved frame-for-frame.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Request identifier minted by the page.
pub type TunnelRequestId = u64;

/// One request; `body` carries cloneable or transferable raw bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TunnelRequestFrame {
    pub id: TunnelRequestId,
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<Vec<u8>>,
}

/// Open one Gateway Remote stream over the worker-local carrier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TunnelStreamOpenFrame {
    pub id: TunnelRequestId,
    pub endpoint: String,
    pub payload: Value,
}

/// Frames the page sends the worker, tagged exactly as the oracle's `t` field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum TunnelInboundFrame {
    /// First inbound frame: the base image URL and ordered data overlays.
    #[serde(rename = "init")]
    Init {
        image: String,
        overlays: Vec<String>,
    },
    #[serde(rename = "req")]
    Request {
        id: TunnelRequestId,
        method: String,
        url: String,
        headers: BTreeMap<String, String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        body: Option<Vec<u8>>,
    },
    #[serde(rename = "stream-open")]
    StreamOpen {
        id: TunnelRequestId,
        endpoint: String,
        payload: Value,
    },
    /// One uplink item for an open Remote stream.
    #[serde(rename = "stream-uplink-item")]
    StreamUplinkItem {
        id: TunnelRequestId,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
    },
    /// Page-side half-close of a Remote stream's uplink.
    #[serde(rename = "stream-uplink-end")]
    StreamUplinkEnd { id: TunnelRequestId },
    /// Page-side cancellation of an in-flight request or stream.
    #[serde(rename = "abort")]
    Abort { id: TunnelRequestId },
}

/// Stable Host failure or worker-carrier failure for one logical stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum TunnelStreamFailure {
    #[serde(rename = "remote")]
    Remote {
        code: String,
        message: String,
        details: Value,
    },
    #[serde(rename = "carrier")]
    Carrier { message: String },
}

/// Frames the worker emits, tagged exactly as the oracle's `t` field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum TunnelOutboundFrame {
    /// Complete response for unary requests and static files.
    #[serde(rename = "res")]
    Response {
        id: TunnelRequestId,
        status: u16,
        headers: BTreeMap<String, String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        body: Option<Vec<u8>>,
        /// Present when the worker itself refused the request.
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    /// Head of a streamed response, followed by chunks and one terminator.
    #[serde(rename = "res-head")]
    ResponseHead {
        id: TunnelRequestId,
        status: u16,
        headers: BTreeMap<String, String>,
    },
    /// One body chunk of a streamed response.
    #[serde(rename = "res-chunk")]
    ResponseChunk { id: TunnelRequestId, chunk: Vec<u8> },
    /// Normal end of a streamed response.
    #[serde(rename = "res-end")]
    ResponseEnd { id: TunnelRequestId },
    /// Failure of a streamed response after its head was sent.
    #[serde(rename = "res-err")]
    ResponseError {
        id: TunnelRequestId,
        message: String,
    },
    /// Worker request to show one VFS text file in the page's read-only viewer.
    #[serde(rename = "view-text")]
    ViewText { path: String, text: String },
    /// One decoded value from a worker-local Gateway Remote stream.
    #[serde(rename = "stream-item")]
    StreamItem {
        id: TunnelRequestId,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
    },
    /// Normal completion of a worker-local Gateway Remote stream.
    #[serde(rename = "stream-end")]
    StreamEnd { id: TunnelRequestId },
    /// Stable Host failure or worker-carrier failure for one logical stream.
    #[serde(rename = "stream-error")]
    StreamError {
        id: TunnelRequestId,
        failure: TunnelStreamFailure,
    },
}
