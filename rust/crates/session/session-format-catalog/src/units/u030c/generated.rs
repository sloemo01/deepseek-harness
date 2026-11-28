//! Build-static first-party Session format migration catalog assembly.
//!
//! The TypeScript package imports concrete codec and migration objects directly.
//! Those implementations belong to sibling migration crates that are owned by
//! other lanes in the Rust port, so this module defines a narrow assembly facade:
//! sibling crates supply their already-implemented objects here, while this unit
//! owns the exact option composition, validation order, child rebinding, and
//! current/historical catalog behavior.

use std::sync::Arc;

use dsh_core::events::KNOWN_SESSION_EVENT_TYPES;
use dsh_session_session_format::SessionFormatError;

use crate::units::u030c::current::{
    validate_installed_current_session_artifact, validate_installed_current_session_header,
};
use crate::units::u030c::format::{
    FormatResult, SessionFormatArtifact, SessionFormatCatalog, SessionFormatCatalogOptions,
    SessionFormatCodec, SessionFormatCurrentEncoder, SessionFormatHeader, SessionFormatJsonValue,
    SessionFormatMigration, create_session_format_catalog,
};

/// Validate a released artifact against its generation-owned vocabulary.
pub type ReleasedArtifactRestorer = Arc<
    dyn Fn(SessionFormatArtifact, &'static [&'static str]) -> FormatResult<SessionFormatArtifact>
        + Send
        + Sync,
>;
/// Validate a released logical header without changing it.
pub type ReleasedHeaderValidator =
    Arc<dyn Fn(&SessionFormatHeader) -> FormatResult<()> + Send + Sync>;
/// Bind complete parent-specific child evidence to the V3→V4 edge.
pub type SessionFormatV3ToV4Factory =
    Arc<dyn Fn(Vec<SessionFormatJsonValue>) -> Arc<dyn SessionFormatMigration> + Send + Sync>;

/// Narrow cross-lane facade for first-party codec/migration implementations.
///
/// Every field corresponds to a direct import in the TypeScript `generated.ts`
/// or `historical.ts`. Rust sibling crates should provide their real objects;
/// no behavior is approximated inside this catalog crate.
#[derive(Clone)]
pub struct FirstPartySessionFormatParts {
    pub released_v0_codec: Arc<dyn SessionFormatCodec>,
    pub released_v1_codec: Arc<dyn SessionFormatCodec>,
    pub released_v2_codec: Arc<dyn SessionFormatCodec>,
    pub released_v3_codec: Arc<dyn SessionFormatCodec>,
    pub released_v4_codec: Arc<dyn SessionFormatCodec>,
    /// Encoder for physical V3 rows; normally the same implementation as `released_v3_codec`.
    pub released_v3_encoder: Arc<dyn SessionFormatCurrentEncoder>,
    /// Encoder for physical V4 rows; normally the same implementation as `released_v4_codec`.
    pub released_v4_encoder: Arc<dyn SessionFormatCurrentEncoder>,
    pub session_format_v0_to_v1: Arc<dyn SessionFormatMigration>,
    pub session_format_v1_to_v2: Arc<dyn SessionFormatMigration>,
    pub session_format_v2_to_v3: Arc<dyn SessionFormatMigration>,
    /// Header-capable but body-refusing unbound V3→V4 edge used by the static catalog.
    pub session_format_v3_to_v4: Arc<dyn SessionFormatMigration>,
    /// Factory equivalent to `createSessionFormatV3ToV4(children)`.
    pub create_session_format_v3_to_v4: SessionFormatV3ToV4Factory,
    pub restore_released_v4_artifact: ReleasedArtifactRestorer,
    pub assert_released_v4_header: ReleasedHeaderValidator,
    pub restore_released_v3_artifact: ReleasedArtifactRestorer,
    pub assert_released_v3_header: ReleasedHeaderValidator,
    /// Exact released V3 reader vocabulary used only by historical restoration.
    pub released_v3_event_types: &'static [&'static str],
}

fn codecs_v0_through_v4(parts: &FirstPartySessionFormatParts) -> Vec<Arc<dyn SessionFormatCodec>> {
    vec![
        parts.released_v0_codec.clone(),
        parts.released_v1_codec.clone(),
        parts.released_v2_codec.clone(),
        parts.released_v3_codec.clone(),
        parts.released_v4_codec.clone(),
    ]
}

fn migrations_v0_through_v3(
    parts: &FirstPartySessionFormatParts,
    v3_to_v4: Arc<dyn SessionFormatMigration>,
) -> Vec<Arc<dyn SessionFormatMigration>> {
    vec![
        parts.session_format_v0_to_v1.clone(),
        parts.session_format_v1_to_v2.clone(),
        parts.session_format_v2_to_v3.clone(),
        v3_to_v4,
    ]
}

fn current_catalog_options(
    parts: &FirstPartySessionFormatParts,
    v3_to_v4: Arc<dyn SessionFormatMigration>,
) -> SessionFormatCatalogOptions {
    let restore_v4_for_current = parts.restore_released_v4_artifact.clone();
    let restore_v4_for_transformed = parts.restore_released_v4_artifact.clone();
    let assert_v4_header = parts.assert_released_v4_header.clone();
    SessionFormatCatalogOptions {
        current_version: 4,
        codecs: codecs_v0_through_v4(parts),
        current_encoder: parts.released_v4_encoder.clone(),
        migrations: migrations_v0_through_v3(parts, v3_to_v4),
        restore_current: Arc::new(move |artifact| {
            let restored = restore_v4_for_current(artifact, KNOWN_SESSION_EVENT_TYPES)?;
            validate_installed_current_session_artifact(&restored)?;
            Ok(restored)
        }),
        restore_transformed_current: Arc::new(move |artifact| {
            restore_v4_for_transformed(artifact, KNOWN_SESSION_EVENT_TYPES)
        }),
        restore_current_header: Arc::new(move |header| {
            assert_v4_header(&header)?;
            validate_installed_current_session_header(&header)?;
            Ok(header)
        }),
    }
}

/// Static assembly shared by current reads and parent-specific historical restoration.
///
/// This is the Rust equivalent of evaluating `sessionFormatCatalogOptions` and
/// `createSessionFormatCatalog(sessionFormatCatalogOptions)` in `generated.ts`.
pub fn create_first_party_session_format_catalog(
    parts: &FirstPartySessionFormatParts,
) -> FormatResult<SessionFormatCatalog> {
    create_session_format_catalog(current_catalog_options(
        parts,
        parts.session_format_v3_to_v4.clone(),
    ))
}

/// Assemble a catalog whose V3→V4 edge knows one parent's historical children.
///
/// `children` is retained unchanged by the migration implementation. An empty
/// vector is the explicit declaration that the parent has no children, matching
/// `createSessionFormatCatalogWithChildren` exactly.
pub fn create_session_format_catalog_with_children(
    children: Vec<SessionFormatJsonValue>,
    parts: &FirstPartySessionFormatParts,
) -> FormatResult<SessionFormatCatalog> {
    let migration = (parts.create_session_format_v3_to_v4)(children);
    create_session_format_catalog(current_catalog_options(parts, migration))
}

/// V0–V3 decoding for historical child identity; never publishes or completes parent catalogs.
pub fn create_historical_session_format_catalog(
    parts: &FirstPartySessionFormatParts,
) -> FormatResult<SessionFormatCatalog> {
    let restore_v3 = parts.restore_released_v3_artifact.clone();
    let restore_v3_transformed = parts.restore_released_v3_artifact.clone();
    let assert_v3_header = parts.assert_released_v3_header.clone();
    let released_v3_event_types = parts.released_v3_event_types;
    create_session_format_catalog(SessionFormatCatalogOptions {
        current_version: 3,
        codecs: vec![
            parts.released_v0_codec.clone(),
            parts.released_v1_codec.clone(),
            parts.released_v2_codec.clone(),
            parts.released_v3_codec.clone(),
        ],
        current_encoder: parts.released_v3_encoder.clone(),
        migrations: vec![
            parts.session_format_v0_to_v1.clone(),
            parts.session_format_v1_to_v2.clone(),
            parts.session_format_v2_to_v3.clone(),
        ],
        restore_current: Arc::new(move |artifact| restore_v3(artifact, released_v3_event_types)),
        restore_transformed_current: Arc::new(move |artifact| {
            restore_v3_transformed(artifact, released_v3_event_types)
        }),
        restore_current_header: Arc::new(move |header| {
            assert_v3_header(&header)?;
            Ok(header)
        }),
    })
}

/// Error exported by the TypeScript facade for unsupported released source policy.
pub fn unsupported_migration_error(reason: impl Into<String>) -> SessionFormatError {
    SessionFormatError::UnsupportedMigration(reason.into())
}
