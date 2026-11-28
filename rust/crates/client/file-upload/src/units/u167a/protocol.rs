//! Authenticated raw-byte route owned by the file-upload service.

/// Host absolute route registered with Connection.
pub const FILE_UPLOAD_PATH: &str = "/api/session/uploadFileBinary";

/// Document-relative form of [`FILE_UPLOAD_PATH`], used by the client runtime.
pub const FILE_UPLOAD_ROUTE: &str = "api/session/uploadFileBinary";
