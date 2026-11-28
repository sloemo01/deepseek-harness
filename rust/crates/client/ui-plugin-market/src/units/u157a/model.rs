//! JSON-safe wire records of the `pluginMarket` Remote namespace.
//!
//! Ported from `packages/boot/plugin-market/src/types.ts` and the validated
//! index records of `packages/util/plugin-market-index/src/types.ts`. Field
//! names and discriminators match the wire exactly; `LocalizedText` is the
//! manifest text form `string | { en, ...locales }`.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};

/// Manifest localized text: a bare string, or a map keyed by locale with `en`
/// required (`packages/util/package-manifest/src/types.ts`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LocalizedText {
    /// One unlocalized string.
    Plain(String),
    /// Locale-keyed text; `en` is always present on the wire.
    Localized(BTreeMap<String, String>),
}

impl LocalizedText {
    /// Resolve the text in a language with the manifest fallback chain:
    /// exact locale, its primary subtag, then `en`, then any entry.
    pub fn resolve(&self, language: &str) -> String {
        match self {
            Self::Plain(text) => text.clone(),
            Self::Localized(map) => {
                if let Some(text) = map.get(language) {
                    return text.clone();
                }
                if let Some(primary) = language.split(['-', '_']).next()
                    && let Some(text) = map.get(primary)
                {
                    return text.clone();
                }
                if let Some(text) = map.get("en") {
                    return text.clone();
                }
                map.values().next().cloned().unwrap_or_default()
            }
        }
    }
}

/// A market-declared category or label: an opaque id's display title.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketDeclaration {
    pub title: LocalizedText,
}

/// A market-declared sort key: its display title and initial direction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketSortKeyDeclaration {
    pub title: LocalizedText,
    pub order: SortDirection,
}

/// Market-defined declarations; absent groups are empty records.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketIndexMetadata {
    #[serde(default)]
    pub categories: BTreeMap<String, MarketDeclaration>,
    #[serde(default)]
    pub labels: BTreeMap<String, MarketDeclaration>,
    #[serde(default, rename = "sortKeys")]
    pub sort_keys: BTreeMap<String, MarketSortKeyDeclaration>,
}

/// Market-defined values of one plugin.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MarketPluginMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default, rename = "sortKeys")]
    pub sort_keys: BTreeMap<String, f64>,
}

/// Where a plugin's source code is published; display only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketRepository {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

/// Where one exact version is installed from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum MarketSource {
    /// An npm package, optionally naming its registry.
    #[serde(rename = "npm")]
    Npm {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        registry: Option<String>,
    },
    /// A pinned Git commit, optionally inside a package directory.
    #[serde(rename = "git")]
    Git {
        url: String,
        commit: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
}

/// Runtime requirements of one version.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketEngines {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh: Option<String>,
}

/// One installable version of a plugin, as the index lists it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarketVersion {
    pub version: String,
    #[serde(rename = "publishTimestamp")]
    pub publish_timestamp: u64,
    pub source: MarketSource,
    #[serde(default)]
    pub engines: MarketEngines,
}

/// The arguments that install one exact version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketInstallTarget {
    /// Install spec accepted by `pnpm add`.
    pub spec: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
}

/// One configured index source and what the last read learned about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketIndexSummary {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<LocalizedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    /// Failure message of the last read when it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// How a plugin relates to the profile's bundles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarketInstallationStatus {
    #[serde(rename = "not-installed")]
    NotInstalled,
    #[serde(rename = "installed")]
    Installed,
    #[serde(rename = "update-available")]
    UpdateAvailable,
    #[serde(rename = "different-version")]
    DifferentVersion,
    #[serde(rename = "provided")]
    Provided,
}

/// A plugin's installation status and the installed version when reported.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketInstallation {
    pub status: MarketInstallationStatus,
    #[serde(
        default,
        rename = "installedVersion",
        skip_serializing_if = "Option::is_none"
    )]
    pub installed_version: Option<String>,
}

/// Whether the running DSH version satisfies a version's `engines.dsh`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarketCompatibility {
    /// The version runs on this DSH; the wire carries `compatible: true` only.
    Compatible {
        /// Type-level marker of the wire discriminator.
        compatible: CompatibleMarker,
    },
    /// The running DSH does not satisfy the version's requirements.
    Incompatible {
        /// Type-level marker of the wire discriminator.
        compatible: IncompatibleMarker,
        /// The running DSH version.
        runtime_version: String,
        /// The unmet requirement, keyed `engines.dsh`.
        requirements: BTreeMap<String, String>,
        /// Whether the profile holds a version exemption for this exact
        /// package and runtime version.
        exempted: bool,
    },
}

/// Marker type of the `compatible: true` wire variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompatibleMarker;

/// Marker type of the `compatible: false` wire variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IncompatibleMarker;

impl MarketCompatibility {
    /// The compatible variant.
    pub fn compatible() -> Self {
        Self::Compatible {
            compatible: CompatibleMarker,
        }
    }

    /// The incompatible variant.
    pub fn incompatible(
        runtime_version: impl Into<String>,
        requirements: BTreeMap<String, String>,
        exempted: bool,
    ) -> Self {
        Self::Incompatible {
            compatible: IncompatibleMarker,
            runtime_version: runtime_version.into(),
            requirements,
            exempted,
        }
    }

    /// Whether the running DSH accepts the version.
    pub fn is_compatible(&self) -> bool {
        matches!(self, Self::Compatible { .. })
    }

    /// Whether a compatibility exemption covers the version.
    pub fn is_exempted(&self) -> bool {
        match self {
            Self::Compatible { .. } => false,
            Self::Incompatible { exempted, .. } => *exempted,
        }
    }

    /// The running DSH version when incompatible; empty when compatible.
    pub fn runtime_version(&self) -> &str {
        match self {
            Self::Compatible { .. } => "",
            Self::Incompatible {
                runtime_version, ..
            } => runtime_version,
        }
    }

    /// The unmet requirement ranges when incompatible.
    pub fn requirements(&self) -> impl Iterator<Item = &String> {
        match self {
            Self::Compatible { .. } => None,
            Self::Incompatible { requirements, .. } => Some(requirements),
        }
        .into_iter()
        .flat_map(|requirements| requirements.values())
    }
}

// Custom serde: the wire carries `compatible` as a bare boolean discriminator.
impl Serialize for MarketCompatibility {
    fn serialize<S: dsh_prelude::serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        use dsh_prelude::serde::ser::SerializeMap;
        match self {
            Self::Compatible { .. } => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("compatible", &true)?;
                map.end()
            }
            Self::Incompatible {
                runtime_version,
                requirements,
                exempted,
                ..
            } => {
                let mut map = serializer.serialize_map(Some(4))?;
                map.serialize_entry("compatible", &false)?;
                map.serialize_entry("runtimeVersion", runtime_version)?;
                map.serialize_entry("requirements", requirements)?;
                map.serialize_entry("exempted", exempted)?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for MarketCompatibility {
    fn deserialize<D: dsh_prelude::serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            compatible: bool,
            #[serde(default, rename = "runtimeVersion")]
            runtime_version: Option<String>,
            #[serde(default)]
            requirements: BTreeMap<String, String>,
            #[serde(default)]
            exempted: bool,
        }
        let wire = Wire::deserialize(deserializer)?;
        Ok(if wire.compatible {
            Self::compatible()
        } else {
            Self::incompatible(
                wire.runtime_version.unwrap_or_default(),
                wire.requirements,
                wire.exempted,
            )
        })
    }
}

/// One listed version with its compatibility and install arguments.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarketListingVersion {
    #[serde(flatten)]
    pub version: MarketVersion,
    pub install: MarketInstallTarget,
    pub compatibility: MarketCompatibility,
    /// Whether `pluginManager.updateBundle` accepts this version for the
    /// installed copy.
    pub update: bool,
}

/// One index plugin with the profile-specific facts a market list displays.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarketListingEntry {
    /// npm package name, unique within its index.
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
    /// Non-empty, in descending SemVer precedence.
    pub versions: Vec<MarketListingVersion>,
    /// The version installed by default, when any version is compatible.
    #[serde(
        default,
        rename = "defaultVersion",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_version: Option<String>,
    pub installation: MarketInstallation,
}

/// Sort direction of a directed order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortDirection {
    #[serde(rename = "asc")]
    Asc,
    #[serde(rename = "desc")]
    Desc,
}

impl SortDirection {
    /// The opposite direction.
    pub fn flipped(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }
}

/// Order of search results; ties keep index order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum MarketSort {
    /// The index's default order.
    #[serde(rename = "index")]
    Index,
    /// Text-match rank, best first; index order without text.
    #[serde(rename = "relevance")]
    Relevance,
    /// Each plugin's latest publish time.
    #[serde(rename = "published")]
    Published { direction: SortDirection },
    /// A declared sort key; plugins without a value follow all others.
    #[serde(rename = "key")]
    Key {
        id: String,
        direction: SortDirection,
    },
}

impl MarketSort {
    /// Whether the order has a direction (`published` or `key`).
    pub fn directed(&self) -> bool {
        matches!(self, Self::Published { .. } | Self::Key { .. })
    }

    /// The direction of a directed order.
    pub fn direction(&self) -> Option<SortDirection> {
        match self {
            Self::Index | Self::Relevance => None,
            Self::Published { direction } | Self::Key { direction, .. } => Some(*direction),
        }
    }
}

/// One page request over one index.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MarketQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    pub sort: MarketSort,
    pub offset: u64,
    pub limit: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<bool>,
    #[serde(default, rename = "fetchedAt", skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<u64>,
}

/// One page of matching plugins with the index facts a market view displays.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarketSearchResult {
    pub url: String,
    pub title: LocalizedText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    pub metadata: MarketIndexMetadata,
    /// Fetch time of the answering document, in Unix milliseconds.
    #[serde(rename = "fetchedAt")]
    pub fetched_at: u64,
    pub entries: Vec<MarketListingEntry>,
    pub total: u64,
    /// `offset` of the next page, or null after the last.
    #[serde(rename = "nextOffset")]
    pub next_offset: Option<u64>,
}

/// Opaque id of a read detail document.
pub type PluginDetailDocumentId = String;

/// Where a detail document comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginDetailOrigin {
    #[serde(rename = "locale")]
    Locale,
    #[serde(rename = "readme")]
    Readme,
    #[serde(rename = "repository")]
    Repository,
}

/// A plugin's long description, or `none` when no source provides one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status")]
pub enum PluginDetail {
    /// The document, decoded as UTF-8 Markdown.
    #[serde(rename = "found")]
    Found {
        origin: PluginDetailOrigin,
        markdown: String,
        document: PluginDetailDocumentId,
    },
    /// No source provides a document.
    #[serde(rename = "none")]
    None,
}

/// A typed Remote failure: its coded error, details JSON, and message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
    /// Structured details of the coded error, as the wire carries them.
    pub details: dsh_prelude::serde_json::Value,
}

impl RemoteFailure {
    /// Construct a failure with empty details.
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: dsh_prelude::serde_json::Value::Null,
        }
    }

    /// Read a string field of the details object.
    pub fn detail_str(&self, field: &str) -> Option<&str> {
        self.details.get(field).and_then(|value| value.as_str())
    }
}
