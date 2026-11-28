//! Validated plugin market index records.

use std::collections::HashMap;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_util_package_manifest::LocalizedText;

/// A market-declared category or label: an opaque id's display title.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketDeclaration {
    pub title: LocalizedText,
}

/// Initial direction of a market-declared sort key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum MarketSortOrder {
    Asc,
    Desc,
}

/// A market-declared sort key: its display title and initial direction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketSortKeyDeclaration {
    pub title: LocalizedText,
    pub order: MarketSortOrder,
}

/// Market-defined declarations; absent groups are empty records.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct MarketIndexMetadata {
    pub categories: HashMap<String, MarketDeclaration>,
    pub labels: HashMap<String, MarketDeclaration>,
    pub sort_keys: HashMap<String, MarketSortKeyDeclaration>,
}

/// Market-defined values of one plugin; category, label, and sort-key ids
/// require index declarations.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct MarketPluginMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Free-form strings, conventionally from package keywords.
    pub keywords: Vec<String>,
    pub labels: Vec<String>,
    /// Unavailable values are omitted; zero remains a measured value.
    pub sort_keys: HashMap<String, f64>,
}

/// Where a plugin's source code is published; display only, never an install source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketRepository {
    /// Absolute http(s) URL of the repository's web page, without credentials,
    /// query, or fragment.
    pub url: String,
    /// Relative POSIX directory of the package inside the repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

/// Where one exact version is installed from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "type", rename_all = "lowercase")]
pub enum MarketSource {
    Npm {
        /// http(s) registry URL; absent means the installing client's configured registry.
        #[serde(skip_serializing_if = "Option::is_none")]
        registry: Option<String>,
    },
    Git {
        /// Canonical https repository URL without credentials, query, or fragment.
        url: String,
        /// Lowercase 40-hex-digit commit SHA.
        commit: String,
        /// Relative POSIX package directory; absent means the repository root.
        #[serde(skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
}

/// Runtime requirements of one version.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketEngines {
    /// SemVer range of DSH versions the version runs on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dsh: Option<String>,
}

/// One installable version of a plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct MarketVersion {
    /// Exact SemVer version, unique within its plugin.
    pub version: String,
    /// Publish time of `version` in Unix seconds.
    pub publish_timestamp: u64,
    pub source: MarketSource,
    pub engines: MarketEngines,
}

/// One installable bundle and its listed versions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketPlugin {
    /// npm package name, unique within its index.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<LocalizedText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    /// Base64 `data:` URL or absolute URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Absolute http(s) URL of a page about the plugin.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// Web page of the plugin's source repository and its package directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<MarketRepository>,
    pub metadata: MarketPluginMetadata,
    /// Non-empty, in descending SemVer precedence.
    pub versions: Vec<MarketVersion>,
}

/// One validated format-1 index; members the format does not define are dropped.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketIndex {
    pub format: u8,
    pub title: LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    pub metadata: MarketIndexMetadata,
    /// Plugins in the index's default order.
    pub plugins: Vec<MarketPlugin>,
}

/// The arguments that install one exact version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MarketInstallTarget {
    /// Install spec accepted by `pnpm add`.
    pub spec: String,
    /// Registry to ask first; absent means the installing client's configured registry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
}
