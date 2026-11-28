//! Migration unit `u009b`: native port of
//! `packages/host/frontend-static/src/index.ts`.
//!
//! This is a host HTTP-resource crate, not a browser UI surface: the native
//! implementation is the fallback resource's exact wire behavior (path
//! resolution, authentication classes, static MIME/cache semantics, index
//! rendering order, cancellation, and error statuses). GPUI is therefore not
//! part of this unit. The still-in-progress webserver and connection lanes are
//! represented by the narrow [`AbortSignal`], [`PeerScope`], [`IndexRenderer`],
//! and [`FallbackSeatRegistry`] facades; their owning implementations supply
//! real signals, peers, index injection, and seat disposal.

mod locales;
mod model;
mod path;
mod static_server;

pub use locales::{MetadataLocale, PluginMetadata, metadata};
pub use model::{
    AbortSignal, AuthRequirement, Config, FallbackSeatRegistry, HTML_MIME, INJECT, IndexRenderer,
    LivePeer, Method, NAME, NeverAbort, PeerScope, ServeError, StaticRequest, StaticResponse,
};
pub use static_server::{
    FallbackResource, apply, insert_document_base, is_hash_addressed, mime_for_extension,
    strict_decode_uri_component,
};
