//! User-facing bundle titles for the packages that register Remote methods.
//!
//! Behavior port of `host/bundle-titles.ts`. A shipped optional feature is a bundle
//! package whose patch rows mount one or more component packages; preferring the
//! containing bundle's localized title keeps the share dialog and the plugin page in
//! agreement. A component no bundle mounts falls back to its own package title.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

use serde_json::Value;

/// Localized titles keyed by lowercase language id.
pub type BundleTitles = BTreeMap<String, String>;

/// One bundle that introduces component packages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleTitleEntry {
    pub name: String,
    /// Localized title; absent on a core bundle that ships no display metadata.
    pub titles: Option<BundleTitles>,
    /// Whether this is a profile/core bundle rather than an installable feature.
    pub core: bool,
}

/// Bundles whose rows are application plumbing, never separately installable features.
///
/// The oracle derives this set from `PROFILE_TEMPLATES` so a template change cannot go
/// unnoticed; the native port reads the same templates from the official-bundles crate,
/// which owns the profile template list in the Rust tree.
pub fn core_bundles() -> &'static HashSet<&'static str> {
    static CORE: OnceLock<HashSet<&'static str>> = OnceLock::new();
    CORE.get_or_init(|| {
        dsh_util_official_bundles::units::u072b::profile_templates()
            .values()
            .flat_map(|template| template.bundles.iter().copied())
            .collect()
    })
}

/// One bundle row that mounts a component package.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BundleTitleRow {
    pub module_name: Option<String>,
}

/// The subset of a plugin-manager bundle this module reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BundleTitleBundle {
    pub name: Option<String>,
    /// Raw bundle metadata title; a literal string or a language map.
    pub title: Option<Value>,
    pub rows: Vec<BundleTitleRow>,
}

/// Normalize one bundle title, which may be a literal string or a language map.
///
/// A literal string becomes the English entry; a language map keeps every non-empty
/// string keyed by its lowercased language. Anything else — or an empty result — is
/// absent.
pub fn normalize_title(title: &Value) -> Option<BundleTitles> {
    if let Some(literal) = title.as_str() {
        if literal.is_empty() {
            return None;
        }
        return Some(BTreeMap::from([("en".to_owned(), literal.to_owned())]));
    }
    let object = title.as_object()?;
    let mut record = BundleTitles::new();
    for (language, value) in object {
        if let Some(text) = value.as_str()
            && !text.is_empty()
        {
            record.insert(language.to_lowercase(), text.to_owned());
        }
    }
    if record.is_empty() {
        None
    } else {
        Some(record)
    }
}

/// Index every bundle's row module names to the bundle title that introduces them.
pub fn bundle_title_map(bundles: &[BundleTitleBundle]) -> HashMap<String, BundleTitleEntry> {
    let mut mapped = HashMap::new();
    for bundle in bundles {
        let Some(name) = bundle.name.as_deref().filter(|name| !name.is_empty()) else {
            continue;
        };
        let core = core_bundles().contains(name);
        let titles = bundle.title.as_ref().and_then(normalize_title);
        if titles.is_none() && !core {
            continue;
        }
        let entry = BundleTitleEntry {
            name: name.to_owned(),
            titles,
            core,
        };
        for row in &bundle.rows {
            if let Some(module) = row
                .module_name
                .as_deref()
                .filter(|module| !module.is_empty())
            {
                mapped.insert(module.to_owned(), entry.clone());
            }
        }
    }
    mapped
}

/// The subset of the plugin manager service this module reads.
#[dsh_prelude::async_trait]
pub trait BundleTitleSource: Send + Sync {
    /// List the bundles the plugin manager reports, or the failure to read the catalog.
    async fn list_bundles(&self) -> Result<Vec<BundleTitleBundle>, String>;
}

/// Read the bundle titles of the current profile.
///
/// The share dialog still works with component-package titles; a missing bundle catalog
/// is not a reason to fail the share itself, so a read failure maps to an empty index
/// exactly as the oracle swallows the manager's error.
pub async fn bundle_titles_of(
    manager: &dyn BundleTitleSource,
) -> HashMap<String, BundleTitleEntry> {
    match manager.list_bundles().await {
        Ok(bundles) => bundle_title_map(&bundles),
        Err(_) => HashMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn core_bundles_match_the_profile_templates() {
        let core = core_bundles();
        for expected in [
            "@deepseek-ai/dsh-base",
            "@deepseek-ai/dsh-acp-app",
            "@deepseek-ai/dsh-web-app",
            "@deepseek-ai/dsh-headless",
            "@deepseek-ai/dsh-sdk-app",
            "@deepseek-ai/dsh-sdk-minimal",
        ] {
            assert!(core.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn literal_titles_become_the_english_entry() {
        assert_eq!(
            normalize_title(&json!("Feature")),
            Some(BTreeMap::from([("en".to_owned(), "Feature".to_owned())]))
        );
        assert_eq!(normalize_title(&json!("")), None);
        assert_eq!(normalize_title(&json!(42)), None);
    }

    #[test]
    fn language_maps_lowercase_keys_and_drop_empty_values() {
        let titles = normalize_title(&json!({"EN": "Feature", "zh": "功能", "ja": ""})).unwrap();
        assert_eq!(titles.get("en").map(String::as_str), Some("Feature"));
        assert_eq!(titles.get("zh").map(String::as_str), Some("功能"));
        assert!(!titles.contains_key("ja"));
        assert_eq!(normalize_title(&json!({"en": ""})), None);
    }

    #[test]
    fn untitled_noncore_bundles_introduce_nothing() {
        let bundles = vec![
            BundleTitleBundle {
                name: Some("@deepseek-ai/dsh-feature".to_owned()),
                title: None,
                rows: vec![BundleTitleRow {
                    module_name: Some("@deepseek-ai/dsh-component".to_owned()),
                }],
            },
            BundleTitleBundle {
                name: Some("@deepseek-ai/dsh-titled".to_owned()),
                title: Some(json!({"en": "Titled"})),
                rows: vec![BundleTitleRow {
                    module_name: Some("@deepseek-ai/dsh-titled-component".to_owned()),
                }],
            },
            // A core bundle without a title still indexes its rows.
            BundleTitleBundle {
                name: Some("@deepseek-ai/dsh-base".to_owned()),
                title: None,
                rows: vec![BundleTitleRow {
                    module_name: Some("@deepseek-ai/dsh-core-component".to_owned()),
                }],
            },
        ];
        let map = bundle_title_map(&bundles);
        assert!(!map.contains_key("@deepseek-ai/dsh-component"));
        let titled = map.get("@deepseek-ai/dsh-titled-component").unwrap();
        assert_eq!(titled.name, "@deepseek-ai/dsh-titled");
        assert!(!titled.core);
        let core = map.get("@deepseek-ai/dsh-core-component").unwrap();
        assert!(core.core);
        assert!(core.titles.is_none());
    }

    struct FailingManager;
    #[dsh_prelude::async_trait]
    impl BundleTitleSource for FailingManager {
        async fn list_bundles(&self) -> Result<Vec<BundleTitleBundle>, String> {
            Err("no catalog".to_owned())
        }
    }

    #[tokio::test]
    async fn an_unreadable_catalog_is_not_a_share_failure() {
        assert!(bundle_titles_of(&FailingManager).await.is_empty());
    }
}
