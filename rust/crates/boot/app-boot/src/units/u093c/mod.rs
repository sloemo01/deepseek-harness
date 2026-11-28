//! Native Rust implementation of `packages/boot/app-boot/src/config-schema/`.
//!
//! Boot-free configuration inspection: collects declared plugin Config schemas
//! from a composed entry list without mounting plugins or evaluating `!!js`
//! expressions, projects native Schemastery graphs into JSON Schema 2020-12,
//! and composes one document with `x-cordis` annotations.
//!
//! Boundary notes:
//!
//! - Plugin module import is JavaScript execution and stays behind
//!   [`collect::SchemaModuleImport`]; the bridge supplies an implementation
//!   backed by the profile runtime resolution.
//! - Lazy schema builders cannot be invoked natively; serialized graphs must
//!   carry resolved `inner` schemas, otherwise projection surfaces the oracle's
//!   error text as entry diagnostics.
//! - Regex pattern portability is decided by a native ECMAScript regex parser
//!   in [`pattern`], mirroring the oracle's regexpp signature comparison.

pub mod collect;
pub mod document;
pub mod index;
pub mod native;
pub mod pattern;
pub mod projector;
pub mod types;

pub use collect::{
    PluginCarrier, PluginInspection, SchemaModuleImport, collect_config_schemas, file_url,
    include_filename,
};
pub use document::build_config_schema_document;
pub use index::generate_config_schema;
pub use native::{decode_native_config_schema, is_native_config_schema};
pub use pattern::{PatternCheck, is_portable_pattern};
pub use projector::{
    AcceptsMissing, ConfigProjection, ConfigProjector, ProjectError, loader_expression_schema,
    project_config,
};
pub use types::{
    CollectedConfigEntry, ConfigJsonSchema, ConfigSchemaDiagnostic, ConfigSchemaEntry,
    ConfigSchemaEntryStatus, DiagnosticLevel, EntryTree, NativePattern, XCordisAnnotations,
};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct StaticImport;

    impl SchemaModuleImport for StaticImport {
        fn import(&self, name: &str, _base_url: &str) -> Result<PluginInspection, String> {
            match name {
                "example-plugin" => Ok(PluginInspection {
                    config: Some(json!({
                        "type": "object",
                        "meta": {},
                        "dict": {
                            "host": { "type": "string", "meta": { "required": true } },
                            "port": { "type": "number", "meta": { "default": 8080 } },
                        },
                    })),
                    native: true,
                    carrier: PluginCarrier::None,
                }),
                other => Err(format!("Cannot find package '{other}'")),
            }
        }
    }

    fn test_profile() -> crate::units::u093a::profile::Profile {
        crate::units::u093a::profile::Profile {
            name: "default".into(),
            dir: std::path::PathBuf::from("/tmp/dsh-test-profile"),
            layers: Vec::new(),
            patch_path: std::path::PathBuf::from("/tmp/dsh-test-profile/cordis.patch.yml"),
            patches: Vec::new(),
            skipped_bundles: Vec::new(),
        }
    }

    #[test]
    fn document_covers_collected_entries() {
        let entries = vec![json!({ "name": "example-plugin", "id": "example" })];
        let document = collect_config_schemas(&test_profile(), &entries, &StaticImport, &[])
            .expect("collection succeeds");
        let xcordis = &document["x-cordis"];
        assert_eq!(xcordis["complete"], json!(true));
        let rows = xcordis["entries"].as_array().expect("entries array");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["status"], json!("schema"));
        assert_eq!(rows[0]["configRef"], json!("#/$defs/config0"));
        // The document carries the composed entry schema with its metadata rules.
        let entry_def = &document["$defs"]["entry"];
        assert!(
            entry_def["required"]
                .as_array()
                .is_some_and(|r| r.iter().any(|v| v == "name"))
        );
    }

    #[test]
    fn import_failure_becomes_positioned_diagnostic() {
        let entries = vec![json!({ "name": "missing-plugin" })];
        let document = collect_config_schemas(&test_profile(), &entries, &StaticImport, &[])
            .expect("collection succeeds");
        let xcordis = &document["x-cordis"];
        assert_eq!(xcordis["complete"], json!(false));
        let rows = xcordis["entries"].as_array().expect("entries array");
        assert_eq!(rows[0]["status"], json!("error"));
        let diagnostics = xcordis["diagnostics"].as_array().expect("diagnostics");
        assert!(diagnostics.iter().any(|d| {
            d["message"]
                .as_str()
                .is_some_and(|m| m.contains("Cannot find package"))
        }));
    }

    #[test]
    fn malformed_rows_do_not_lose_siblings() {
        let entries = vec![json!("not-a-mapping"), json!({ "name": "example-plugin" })];
        let document = collect_config_schemas(&test_profile(), &entries, &StaticImport, &[])
            .expect("collection succeeds");
        let rows = document["x-cordis"]["entries"].as_array().expect("entries");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["status"], json!("error"));
        assert_eq!(rows[1]["status"], json!("schema"));
    }

    #[test]
    fn unknown_builtin_reports_error() {
        let entries = vec![json!({ "name": "cordis:nothing" })];
        let document = collect_config_schemas(&test_profile(), &entries, &StaticImport, &[])
            .expect("collection succeeds");
        assert_eq!(document["x-cordis"]["complete"], json!(false));
    }

    #[test]
    fn group_children_are_collected() {
        let entries = vec![json!({
            "name": "cordis:group",
            "config": [{ "name": "example-plugin" }],
        })];
        let document = collect_config_schemas(&test_profile(), &entries, &StaticImport, &[])
            .expect("collection succeeds");
        let rows = document["x-cordis"]["entries"].as_array().expect("entries");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["tree"], json!("group"));
        assert_eq!(rows[1]["path"], json!("/0/config/0"));
    }
}
