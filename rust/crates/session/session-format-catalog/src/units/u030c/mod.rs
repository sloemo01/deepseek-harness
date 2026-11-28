//! Migration unit `u030c`: first-party Session format migration catalog.
//!
//! Owns the Rust port of `packages/session/session-format-catalog`: physical
//! catalog orchestration, generated/historical assembly, parent-child V3→V4
//! rebinding, installed current validation, and the image-offload projection.
//! Concrete generation codecs/migrations remain in their owning sibling crates
//! and enter through the narrow `FirstPartySessionFormatParts` facade.

pub mod assembly;
pub mod current;
pub mod format;
pub mod generated;

pub use assembly::{
    create_session_format_catalog_with_children, historical_session_format_catalog,
    session_format_catalog,
};
pub use current::{
    CURRENT_SESSION_MESSAGE_PROJECTIONS, ImageOffloadProjection, SessionMessageProjection,
    SessionMessageProjectionContext, offload_message_images, project_image_offload,
    validate_installed_current_session_artifact, validate_installed_current_session_header,
};
pub use dsh_session_session_format::SessionFormatError;
pub use format::{
    FormatResult, SessionFormatArtifact, SessionFormatArtifactDecoder,
    SessionFormatArtifactRestorer, SessionFormatCatalog, SessionFormatCatalogOptions,
    SessionFormatCodec, SessionFormatCurrentEncoder, SessionFormatEvent,
    SessionFormatEventCollector, SessionFormatEventRun, SessionFormatHeader,
    SessionFormatHeaderReadResult, SessionFormatHeaderRestorer, SessionFormatJsonValue,
    SessionFormatMigration, SessionFormatMigrationContext, SessionFormatMigrationSourceKind,
    SessionFormatMigrationStage, SessionFormatMigrationStageInput, SessionFormatMigrationStream,
    SessionFormatRecovery, SessionFormatRestore, SessionFormatRestoreOptions,
    SessionFormatValidation, create_session_format_catalog, inspect_session_format_version,
    snapshot_session_format_header,
};
pub use generated::{
    FirstPartySessionFormatParts, ReleasedArtifactRestorer, ReleasedHeaderValidator,
    SessionFormatV3ToV4Factory, create_first_party_session_format_catalog,
    create_historical_session_format_catalog, unsupported_migration_error,
};
