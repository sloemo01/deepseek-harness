//! Native Rust port of `packages/client/file-upload` unit `u167a`.
//!
//! The unit implements both halves of the oracle package: the Session-addressed
//! client runtime and the Host service that stores streamed bytes, mints
//! per-Agent receipts, binds them to prompts, and exposes the authenticated
//! raw-byte HTTP route.  Cross-lane Cordis services are represented by narrow
//! async facades documented in [`host`].

pub mod client;
pub mod error;
pub mod host;
pub mod http;
pub mod live_agent;
pub mod metadata;
pub mod protocol;
pub mod stream;
pub mod types;

#[cfg(test)]
mod tests;

pub use client::{
    ClientUploadResult, FileUploadBody, FileUploadClientError, FileUploadProgress,
    FileUploadRemoteFacade, FileUploadRequest, FileUploadResponse, FileUploadRuntime,
    FileUploadTransport, ProgressCallback, ReqwestUploadTransport, UploadData, encode_query,
    parse_file_upload_response, parse_image_upload_response,
};
pub use error::{CancellationToken, RemoteError, RemoteResult, StoreFailure};
pub use host::{
    AgentFacade, AgentRegistryFacade, AgentResolver, AgentResolverRegistration, AttachmentFacade,
    FileUploadIntake, FileUploads, HostUploadError, HostUploadResult, PromptFileBinding,
    ResolverAlreadyRegistered, SaveFileStreamAttachment, SessionKey, UploadImageStreamRequest,
    UploadStreamRequest, file_not_staged, image_media_type, read_at_most,
    resolve_command_file_receipt,
};
pub use http::{UploadHttpRequest, UploadHttpResponse, handle_file_upload_http};
pub use live_agent::{
    LiveAgentFacade, LiveAgentRegistryFacade, LiveAgentResolver, MaterializedSessionMap,
    MaterializedSessionProvider,
};
pub use metadata::{
    CLIENT_IMMEDIATELY, CLIENT_PACKAGE_INJECT, CLIENT_PLATFORM, PACKAGE_NAME, PLUGIN_ID,
    PLUGIN_LOCALE_METADATA, PluginLocaleMetadata,
};
pub use protocol::{FILE_UPLOAD_PATH, FILE_UPLOAD_ROUTE};
pub use stream::{
    ByteStream, byte_stream_from_bytes, byte_stream_from_chunks, empty_byte_stream,
    failing_byte_stream,
};
pub use types::{
    AttachmentId, EncodedFileUploadRequest, FileAttachmentRef, FileUploadReceiptId,
    FileUploadValue, ImageAttachmentLimits, ImageAttachmentRef, ImageDimensions, ImageMediaType,
    ImageUploadValue, SaveImageAttachment, SessionId, StagedAttachment,
};

/// Cordis injection names declared by the browser client oracle.
pub const CLIENT_INJECT: &[&str] = &["remote"];

/// Cordis injection names declared by the host service oracle.
pub const HOST_INJECT: &[&str] = &["agents", "attachments", "commands", "connection"];
