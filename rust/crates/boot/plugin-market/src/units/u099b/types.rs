//! JSON-safe records and events of the plugin market Remote namespace.
//!
//! Ported from `packages/boot/plugin-market/src/types.ts` plus the wire types of
//! `@deepseek-ai/dsh-plugin-market-index` (`packages/util/plugin-market-index/src/types.ts`).

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};

/// A localized text: a bare string or per-language strings with required `en`.
///
/// Wire-compatible with the TypeScript `string | Record<language, string>` union.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", untagged)]
pub enum LocalizedText {
    /// One text for every language.
    Plain(String),
    /// Per-language texts; `en` is guaranteed present by validation.
    Localized(BTreeMap<String, String>),
}

impl LocalizedText {
    /// Every language variant of the text.
    pub fn variants(&self) -> Vec<&str> {
        match self {
            Self::Plain(text) => vec![text.as_str()],
            Self::Localized(map) => map.values().map(String::as_str).collect(),
        }
    }

    /// The English text, when one exists.
    pub fn english(&self) -> Option<&str> {
        match self {
            Self::Plain(text) => Some(text.as_str()),
            Self::Localized(map) => map.get("en").map(String::as_str),
        }
    }
}

/// A market-declared category or label: an opaque id's display title.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketDeclaration {
    pub title: LocalizedText,
}

/// A market-declared sort key: its display title and initial direction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketSortKeyDeclaration {
    pub title: LocalizedText,
    pub order: SortDirection,
}

/// `asc` or `desc` ordering direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum SortDirection {
    Asc,
    Desc,
}

/// Market-defined declarations; absent groups are empty records.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketIndexMetadata {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub categories: BTreeMap<String, MarketDeclaration>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, MarketDeclaration>,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        rename = "sortKeys"
    )]
    pub sort_keys: BTreeMap<String, MarketSortKeyDeclaration>,
}

/// Market-defined values of one plugin; category, label, and sort-key ids require index declarations.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketPluginMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        rename = "sortKeys"
    )]
    pub sort_keys: BTreeMap<String, f64>,
}

/// Where a plugin's source code is published; display only, never an install source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketRepository {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

/// Where one exact version is installed from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "type")]
pub enum MarketSource {
    #[serde(rename = "npm")]
    Npm {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        registry: Option<String>,
    },
    #[serde(rename = "git")]
    Git {
        url: String,
        commit: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
}

/// Runtime requirements of one version.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketEngines {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh: Option<String>,
}

/// One installable version of a plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct MarketVersion {
    pub version: String,
    pub publish_timestamp: i64,
    pub source: MarketSource,
    #[serde(default)]
    pub engines: MarketEngines,
}

/// One installable bundle and its listed versions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketPlugin {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<LocalizedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<MarketRepository>,
    #[serde(default)]
    pub metadata: MarketPluginMetadata,
    pub versions: Vec<MarketVersion>,
}

/// One validated format-1 index; members the format does not define are dropped.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketIndex {
    pub format: u32,
    pub title: LocalizedText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    #[serde(default)]
    pub metadata: MarketIndexMetadata,
    pub plugins: Vec<MarketPlugin>,
}

/// The arguments that install one exact version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketInstallTarget {
    pub spec: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
}

/// One configured index source and what the last read learned about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketIndexSummary {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<LocalizedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// How a plugin relates to the profile's bundles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum MarketInstallationStatus {
    NotInstalled,
    Installed,
    UpdateAvailable,
    DifferentVersion,
    Provided,
}

/// A plugin's installation status and the installed version when the profile reports one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct MarketInstallation {
    pub status: MarketInstallationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_version: Option<String>,
}

/// Whether the running DSH version satisfies a version's `engines.dsh`.
///
/// Wire shape is the TypeScript discriminated union `{compatible: true}` or
/// `{compatible: false, runtimeVersion, requirements, exempted}`.
#[derive(Debug, Clone, PartialEq)]
pub enum MarketCompatibility {
    Compatible,
    Incompatible {
        runtime_version: String,
        requirements: BTreeMap<String, String>,
        exempted: bool,
    },
}

impl Serialize for MarketCompatibility {
    fn serialize<S: dsh_prelude::serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        use dsh_prelude::serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        match self {
            Self::Compatible => {
                map.serialize_entry("compatible", &true)?;
            }
            Self::Incompatible {
                runtime_version,
                requirements,
                exempted,
            } => {
                map.serialize_entry("compatible", &false)?;
                map.serialize_entry("runtimeVersion", runtime_version)?;
                map.serialize_entry("requirements", requirements)?;
                map.serialize_entry("exempted", exempted)?;
            }
        }
        map.end()
    }
}

impl MarketCompatibility {
    /// Whether the version runs on this DSH.
    pub fn is_compatible(&self) -> bool {
        matches!(self, Self::Compatible)
    }

    /// Serialize to the TypeScript wire shape: `{compatible: true}` or the full incompatibility record.
    pub fn to_wire(&self) -> dsh_prelude::serde_json::Value {
        use dsh_prelude::serde_json::{Map, Value, json};
        match self {
            Self::Compatible => json!({ "compatible": true }),
            Self::Incompatible {
                runtime_version,
                requirements,
                exempted,
            } => {
                let mut object = Map::new();
                object.insert("compatible".into(), Value::Bool(false));
                object.insert("runtimeVersion".into(), json!(runtime_version));
                object.insert(
                    "requirements".into(),
                    dsh_prelude::serde_json::to_value(requirements).unwrap_or(Value::Null),
                );
                object.insert("exempted".into(), Value::Bool(*exempted));
                Value::Object(object)
            }
        }
    }
}

/// One listed version with its compatibility and the arguments that install it.
#[derive(Debug, Clone, PartialEq)]
pub struct MarketListingVersion {
    pub version: MarketVersion,
    pub install: MarketInstallTarget,
    pub compatibility: MarketCompatibility,
    pub update: bool,
}

/// One index plugin with the profile-specific facts a market list displays.
#[derive(Debug, Clone, PartialEq)]
pub struct MarketListingEntry {
    pub plugin: MarketPlugin,
    /// Non-empty, in descending SemVer precedence.
    pub versions: Vec<MarketListingVersion>,
    pub default_version: Option<String>,
    pub installation: MarketInstallation,
}

/// Order of search results; ties keep index order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "lowercase")]
pub enum MarketSort {
    Index,
    Relevance,
    Published {
        direction: SortDirection,
    },
    Key {
        id: String,
        direction: SortDirection,
    },
}

/// One page request over one index; an id the index does not declare matches no plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct MarketQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    pub sort: MarketSort,
    pub offset: u64,
    pub limit: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<f64>,
}

/// One page of matching plugins with the index facts a market view displays.
#[derive(Debug, Clone, PartialEq)]
pub struct MarketSearchResult {
    pub url: String,
    pub title: LocalizedText,
    pub description: Option<LocalizedText>,
    pub metadata: MarketIndexMetadata,
    /// Fetch time of the document answering this page, in Unix milliseconds.
    pub fetched_at: f64,
    pub entries: Vec<MarketListingEntry>,
    pub total: usize,
    pub next_offset: Option<u64>,
}

/// Opaque id of a read detail document.
pub type PluginDetailDocumentId = String;

/// Where a detail document comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum PluginDetailOrigin {
    Locale,
    Readme,
    Repository,
}

/// A plugin's long description, or `none` when no source provides one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "status", rename_all = "lowercase")]
pub enum PluginDetail {
    Found {
        origin: PluginDetailOrigin,
        markdown: String,
        document: PluginDetailDocumentId,
    },
    None,
}
