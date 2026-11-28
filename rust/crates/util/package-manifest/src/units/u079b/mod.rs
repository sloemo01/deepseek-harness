//! Rust port of `packages/util/package-manifest` (unit `u079b`).
//!
//! Public package manifest and plugin display types. The TypeScript original
//! exports types only; the Rust port adds serde deserialization since readers
//! validate JSON at the parser boundary. Each reader still owns validation
//! and resolved defaults.

use std::collections::HashMap;

use dsh_prelude::serde::{Deserialize, Serialize};

/// Package identity and metadata; local profile readers may accept a partial
/// declaration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", default)]
pub struct DshPackageManifest {
    /// Published npm package name.
    pub name: String,
    /// Published npm package version.
    pub version: String,
    /// Package summary for discovery and display.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// SVG, PNG, JPEG, or WebP file relative to this manifest's directory, at
    /// most 256 KiB and contained there after realpath resolution.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Prevent npm publication, for example for local profile projects.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private: Option<bool>,
    /// Packages installed alongside this package.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependencies: Option<HashMap<String, String>>,
    /// Packages that may be absent when installation or platform checks skip them.
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "optionalDependencies"
    )]
    pub optional_dependencies: Option<HashMap<String, String>>,
    /// Compatible versions of packages supplied by the consuming project.
    #[serde(skip_serializing_if = "Option::is_none", rename = "peerDependencies")]
    pub peer_dependencies: Option<HashMap<String, String>>,
    /// Runtime requirements; DSH compatibility is declarative until a reader
    /// enforces it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engines: Option<DshEnginesManifest>,
    /// DSH-specific author declarations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dsh: Option<DshManifest>,
}

/// Public author fields under `package.json.dsh`; a package may declare
/// several roles.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", default)]
pub struct DshManifest {
    /// Manifest format version, independent of the npm package and Session
    /// format versions.
    #[serde(skip_serializing_if = "Option::is_none", rename = "manifestVersion")]
    pub manifest_version: Option<u32>,
    /// Bundle metadata consumed by the profile launcher.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundle: Option<DshBundleManifest>,
    /// Profile metadata consumed by the profile launcher.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<DshProfileManifest>,
    /// Client module loading and build metadata.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client: Option<DshClientManifest>,
}

/// Literal text or translations indexed by lowercase language id, with a
/// required English fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", untagged)]
pub enum LocalizedText {
    /// One plain string for every locale.
    Plain(String),
    /// Translations by lowercase language id; `en` is required.
    Localized(HashMap<String, String>),
}

impl LocalizedText {
    /// Every locale's value, or the one plain string.
    pub fn values(&self) -> Vec<&str> {
        match self {
            Self::Plain(text) => vec![text.as_str()],
            Self::Localized(map) => map.values().map(String::as_str).collect(),
        }
    }

    /// The English fallback when present.
    pub fn english(&self) -> Option<&str> {
        match self {
            Self::Plain(text) => Some(text.as_str()),
            Self::Localized(map) => map.get("en").map(String::as_str),
        }
    }
}

/// Validated plugin display fields and diagnostics from exported locales,
/// manifests, or icon files.
#[derive(Debug, Clone, Default)]
pub struct PluginLocalizedMeta {
    /// Display title; omission preserves the consumer's technical-name fallback.
    pub title: Option<LocalizedText>,
    /// Display introduction after locale and package-field fallback.
    pub description: Option<LocalizedText>,
    /// Base64 image data URL from a package root's manifest icon or an
    /// exported `<specifier>/icon`; render as an image, not inline markup.
    pub icon: Option<String>,
    /// Unmodified local metadata diagnostic; the plugin remains manageable.
    pub error: Option<String>,
}

/// Runtime version requirements under `package.json.engines`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", default)]
pub struct DshEnginesManifest {
    /// Compatible DSH versions as a SemVer range, including an exact version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dsh: Option<String>,
    /// Compatible Node.js versions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// Compatible npm versions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub npm: Option<String>,
    /// Requirements for additional runtimes or package managers.
    #[serde(flatten)]
    pub other: HashMap<String, String>,
}

/// The configuration layer exported by a bundle package.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", default)]
pub struct DshBundleManifest {
    /// Supported Node Host platform names; omission allows every operating system.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platforms: Option<Vec<String>>,
    /// One patch file path, or an ordered list applied in sequence, each
    /// relative to the declaring package root.
    pub patch: PatchPaths,
    /// Show the bundle in GUI lists before the profile enables or installs
    /// it; omission means true.
    #[serde(skip_serializing_if = "Option::is_none", rename = "listedByDefault")]
    pub listed_by_default: Option<bool>,
}

impl Default for DshBundleManifest {
    fn default() -> Self {
        Self {
            platforms: None,
            patch: PatchPaths::Multiple(vec![]),
            listed_by_default: None,
        }
    }
}

/// One patch path or an ordered list, matching `string | string[]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", untagged)]
pub enum PatchPaths {
    /// One patch file path.
    Single(String),
    /// An ordered list applied in sequence.
    Multiple(Vec<String>),
}

/// The bundle composition declared by a profile directory.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", default)]
pub struct DshProfileManifest {
    /// Ordered bundle layer list, using installed package names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundles: Option<Vec<String>>,
}

/// Client module declaration read by client-modules and the client build.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", default)]
pub struct DshClientManifest {
    /// Client platform identifier; the Web consumer selects `web`.
    pub platform: String,
    /// Informational package-name dependencies, not Cordis service injection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inject: Option<Vec<String>>,
    /// Boot phase-one registration barrier; absent means the shared
    /// application batch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub immediately: Option<bool>,
    /// Exact module-table requests beyond the implicit client baseline,
    /// including subpaths such as `<pkg>/client`; absent means baseline
    /// externals only. Type-only imports are erased and create no module
    /// request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external: Option<Vec<String>>,
}

// ---------------------------------------------------------------------------
// client-module.ts: browser module artifact types. The JavaScript factory and
// stylesheet-producer shapes are JS-compatibility-bridge concepts; in native
// Rust they are opaque handles owned by the bridge, so the port carries the
// descriptor metadata and documents the boundary.
// ---------------------------------------------------------------------------

/// Metadata of one module artifact, with independently evaluated stylesheet
/// text. Stylesheet production stays inside the JS compatibility bridge; this
/// record carries the keys the bridge reported.
#[derive(Debug, Clone, Default)]
pub struct ClientModuleMeta {
    /// Stylesheets keyed by their path within the module's owning package,
    /// such as `src/client/App.module.css`.
    pub stylesheets: HashMap<String, String>,
}

/// One executable browser entry or package-local chunk, identified by id.
/// Factory evaluation is a JS-bridge operation and not representable natively.
#[derive(Debug, Clone)]
pub struct DshClientModuleManifest {
    /// The module's stable identifier.
    pub id: String,
    /// Package-local chunk path when the module splits one out.
    pub chunk: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json;

    #[test]
    fn manifest_json_round_trip() {
        let json = serde_json::json!({
            "name": "@deepseek-ai/dsh-test",
            "version": "1.0.0",
            "engines": { "dsh": ">=0.1", "node": ">=24", "bun": ">=1" },
            "dsh": {
                "manifestVersion": 1,
                "bundle": { "patch": ["a.yml", "b.yml"], "listedByDefault": false }
            }
        });
        let manifest: DshPackageManifest = serde_json::from_value(json).unwrap();
        assert_eq!(manifest.name, "@deepseek-ai/dsh-test");
        let engines = manifest.engines.unwrap();
        assert_eq!(engines.dsh.as_deref(), Some(">=0.1"));
        assert_eq!(engines.other.get("bun").map(String::as_str), Some(">=1"));
        let dsh = manifest.dsh.unwrap();
        assert_eq!(dsh.manifest_version, Some(1));
        let bundle = dsh.bundle.unwrap();
        match bundle.patch {
            PatchPaths::Multiple(paths) => assert_eq!(paths, vec!["a.yml", "b.yml"]),
            PatchPaths::Single(_) => panic!("list patch must parse as Multiple"),
        }
        assert_eq!(bundle.listed_by_default, Some(false));
    }

    #[test]
    fn localized_text_untagged() {
        let plain: LocalizedText = serde_json::from_value(serde_json::json!("hi")).unwrap();
        assert_eq!(plain.english(), Some("hi"));
        let map: LocalizedText =
            serde_json::from_value(serde_json::json!({"en": "hi", "zh": ""})).unwrap();
        assert_eq!(map.values().len(), 2);
    }
}
