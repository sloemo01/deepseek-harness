//! Profile schema generation: composition diagnostics, runtime resolution,
//! and boot-free discovery.
//!
//! Mirrors `packages/boot/app-boot/src/config-schema/index.ts`. Composition
//! and diagnostics stay native; module resolution and import execution belong
//! to the [`SchemaModuleImport`] boundary supplied by the caller.

use super::collect::{SchemaModuleImport, collect_config_schemas};
use super::types::ConfigSchemaDiagnostic;
use crate::units::u093a::patch::apply_entry_patches;
use crate::units::u093a::profile::Profile;
use serde_json::Value;

pub use super::types::NativeConfigSchema;

/// Generate JSON Schema for a prepared profile's ordered patch layers without
/// mounting plugins or evaluating expressions. Imports, Config getters, and
/// lazy builders execute trusted code in the importing runtime. Native
/// validators and transform callbacks are not executed. Supplied layers are
/// not mutated. Profile preparation, layer selection, process streams, and
/// exit policy belong to the caller.
///
/// * `profile` — prepared on-disk profile whose directory anchors root module
///   and include resolution.
/// * `layers` — already parsed patch lists in application order, including
///   caller-selected home and argv overlays.
/// * `importer` — module import boundary backed by the same immutable package
///   resolution used for profile boot.
///
/// Returns the JSON Schema document with declaration references, partial
/// results, and diagnostics under `x-cordis`.
pub fn generate_config_schema(
    profile: &Profile,
    layers: &[Vec<Value>],
    importer: &dyn SchemaModuleImport,
) -> Result<Value, String> {
    let mut diagnostics: Vec<ConfigSchemaDiagnostic> = Vec::new();
    for skipped in &profile.skipped_bundles {
        diagnostics.push(ConfigSchemaDiagnostic::error(
            None,
            format!(
                "Selected profile bundle {} could not be loaded; repair or remove its bundle selection.",
                serde_json::to_string(&skipped.package_name).unwrap_or_default()
            ),
        ));
    }
    // The same single apply-entry-patches call the boot include makes, over an
    // empty entry list; skipped-patch warnings become composition diagnostics.
    let flat: Vec<Value> = layers.iter().flatten().cloned().collect();
    let (application, warnings) = apply_entry_patches(&[], &flat);
    for warning in warnings {
        diagnostics.push(ConfigSchemaDiagnostic::warning(None, warning));
    }
    collect_config_schemas(profile, &application.data, importer, &diagnostics)
}
