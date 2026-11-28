//! Build-static first-party Session format migration catalog assembly.
//!
//! Ports `generated.ts`, `children.ts`, and `historical.ts` from
//! `packages/session/session-format-catalog`. The direct sibling-crate
//! construction mirrors the oracle's generated direct imports: historical
//! readability is independent of mounted plugins. Assembly is built on the
//! canonical `dsh_session_session_format` catalog traits (`u034a`), the same
//! seam the versioned format crates implement.

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use dsh_core::events::KNOWN_SESSION_EVENT_TYPES;
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::units::u034a::{
    SessionFormatArtifact, SessionFormatCatalog, SessionFormatCatalogOptions, SessionFormatHeader,
    SessionFormatMigration,
};
use dsh_session_session_format_v0_to_v1::units::u025a::{
    SessionFormatV0ToV1Migration, released_v0_session_format_codec,
    released_v1_session_format_codec,
};
use dsh_session_session_format_v1_to_v2::units::u042c::{
    ReleasedV2SessionFormatCodec, SessionFormatV1ToV2Migration,
};
use dsh_session_session_format_v2_to_v3::units::u027a::catalog::{
    ReleasedV3SessionFormatCodec, SessionFormatV2ToV3Migration, assert_released_v3_header,
    released_v3_session_format_codec, restore_released_v3_artifact,
};
use dsh_session_session_format_v3_to_v4::units::u034b::migration::assert_released_v4_header;
use dsh_session_session_format_v3_to_v4::units::u034b::{
    RELEASED_V3_EVENT_TYPES, ReleasedV4SessionFormatCodec, SessionFormatV3ToV4Migration,
    create_session_format_v3_to_v4, restore_released_v4_artifact,
};

use super::current::{
    validate_installed_current_session_artifact, validate_installed_current_session_header,
};

fn known_session_event_types() -> &'static HashSet<String> {
    static KNOWN: OnceLock<HashSet<String>> = OnceLock::new();
    KNOWN.get_or_init(|| {
        KNOWN_SESSION_EVENT_TYPES
            .iter()
            .map(|kind| (*kind).to_owned())
            .collect()
    })
}

fn released_v3_event_types() -> &'static HashSet<String> {
    static RELEASED: OnceLock<HashSet<String>> = OnceLock::new();
    RELEASED.get_or_init(|| {
        RELEASED_V3_EVENT_TYPES
            .iter()
            .map(|kind| (*kind).to_owned())
            .collect()
    })
}

/// Exact released V3 reader vocabulary, owned by the v3→v4 crate like the oracle.
pub fn released_v3_event_type_set() -> &'static HashSet<String> {
    released_v3_event_types()
}

/// Static assembly shared by current reads and parent-specific historical restoration.
///
/// This is the Rust equivalent of evaluating `sessionFormatCatalogOptions` in
/// `generated.ts` with one chosen V3→V4 edge.
fn first_party_catalog_options(
    v3_to_v4: Arc<dyn SessionFormatMigration>,
) -> SessionFormatCatalogOptions {
    SessionFormatCatalogOptions {
        current_version: 4,
        codecs: vec![
            Arc::new(released_v0_session_format_codec()),
            Arc::new(released_v1_session_format_codec()),
            Arc::new(ReleasedV2SessionFormatCodec),
            released_v3_session_format_codec(),
            Arc::new(ReleasedV4SessionFormatCodec),
        ],
        current_encoder: Arc::new(ReleasedV4SessionFormatCodec),
        migrations: vec![
            Arc::new(SessionFormatV0ToV1Migration),
            Arc::new(SessionFormatV1ToV2Migration),
            Arc::new(SessionFormatV2ToV3Migration),
            v3_to_v4,
        ],
        restore_current: Arc::new(|artifact: SessionFormatArtifact| {
            let restored = restore_released_v4_artifact(artifact, known_session_event_types())?;
            validate_installed_current_session_artifact_map(&restored)?;
            Ok(restored)
        }),
        restore_transformed_current: Arc::new(|artifact: SessionFormatArtifact| {
            restore_released_v4_artifact(artifact, known_session_event_types())
        }),
        restore_current_header: Arc::new(|header: SessionFormatHeader| {
            assert_released_v4_header(&header)?;
            validate_installed_current_session_header_map(&header)?;
            Ok(header)
        }),
    }
}

/// `validate_installed_current_session_artifact` accepts the canonical map-typed artifact.
fn validate_installed_current_session_artifact_map(
    artifact: &SessionFormatArtifact,
) -> Result<(), SessionFormatError> {
    validate_installed_current_session_artifact(&super::format::SessionFormatArtifact {
        header: dsh_prelude::serde_json::Value::Object(artifact.header.clone()),
        inherited_event_count: artifact.inherited_event_count,
        events: artifact
            .events
            .iter()
            .map(|event| dsh_prelude::serde_json::Value::Object(event.clone()))
            .collect(),
    })
}

fn validate_installed_current_session_header_map(
    header: &SessionFormatHeader,
) -> Result<(), SessionFormatError> {
    validate_installed_current_session_header(&dsh_prelude::serde_json::Value::Object(
        header.clone(),
    ))
}

fn build_catalog(options: SessionFormatCatalogOptions) -> SessionFormatCatalog {
    SessionFormatCatalog::new(options).expect(
        "first-party Session format catalog assembly is build-static and must compile; \
         a failure here is a compile-time composition defect in the format crates",
    )
}

/// Physical codec dispatch and complete adjacent chain, independent of mounted plugins.
///
/// Equivalent to the oracle's module-load `sessionFormatCatalog` singleton: the
/// unbound V3→V4 edge refuses body restoration without explicit child evidence.
pub fn session_format_catalog() -> &'static SessionFormatCatalog {
    static CATALOG: OnceLock<SessionFormatCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        build_catalog(first_party_catalog_options(Arc::new(
            SessionFormatV3ToV4Migration::header_only(),
        )))
    })
}

/// Assemble a catalog whose V3→V4 edge knows one parent's historical children.
///
/// `children` is retained unchanged by the migration implementation. An empty
/// vector is the explicit declaration that the parent has no children.
pub fn create_session_format_catalog_with_children(
    children: Vec<dsh_prelude::serde_json::Value>,
) -> SessionFormatCatalog {
    build_catalog(first_party_catalog_options(Arc::new(
        create_session_format_v3_to_v4(children),
    )))
}

/// V0–V3 decoding for historical child identity; never publishes or completes parent catalogs.
pub fn historical_session_format_catalog() -> &'static SessionFormatCatalog {
    static CATALOG: OnceLock<SessionFormatCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        build_catalog(SessionFormatCatalogOptions {
            current_version: 3,
            codecs: vec![
                Arc::new(released_v0_session_format_codec()),
                Arc::new(released_v1_session_format_codec()),
                Arc::new(ReleasedV2SessionFormatCodec),
                released_v3_session_format_codec(),
            ],
            current_encoder: released_v3_session_format_codec(),
            migrations: vec![
                Arc::new(SessionFormatV0ToV1Migration),
                Arc::new(SessionFormatV1ToV2Migration),
                Arc::new(SessionFormatV2ToV3Migration),
            ],
            restore_current: Arc::new(|artifact: SessionFormatArtifact| {
                restore_released_v3_artifact(artifact, released_v3_event_types())
            }),
            restore_transformed_current: Arc::new(|artifact: SessionFormatArtifact| {
                restore_released_v3_artifact(artifact, released_v3_event_types())
            }),
            restore_current_header: Arc::new(|header: SessionFormatHeader| {
                assert_released_v3_header(&header)?;
                Ok(header)
            }),
        })
    })
}

/// Error exported by the oracle facade for unsupported released source policy.
pub fn unsupported_migration_error(reason: impl Into<String>) -> SessionFormatError {
    SessionFormatError::UnsupportedMigration(reason.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_party_catalog_compiles_the_complete_chain() {
        assert_eq!(session_format_catalog().current_version(), 4);
        assert_eq!(historical_session_format_catalog().current_version(), 3);
        assert_eq!(
            create_session_format_catalog_with_children(vec![]).current_version(),
            4
        );
    }

    #[test]
    fn unbound_v3_to_v4_edge_refuses_body_restoration() {
        let migration = SessionFormatV3ToV4Migration::header_only();
        use dsh_session_session_format::units::u034a::SessionFormatMigration;
        assert!(migration.create_stage(dsh_session_session_format::units::u034a::SessionFormatMigrationStageInput {
            source_header: dsh_prelude::serde_json::Map::new(),
            target_header: dsh_prelude::serde_json::Map::new(),
            source_inherited_event_count: None,
            source_kind: dsh_session_session_format::units::u034a::SessionFormatMigrationSourceKind::Decoded,
        }).is_err());
    }
}
