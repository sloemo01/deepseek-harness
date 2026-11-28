//! Installed-plugin Remote methods a share may offer its viewers.
//!
//! Behavior port of `host/shareable-catalog.ts`. The catalog is read from the host's
//! live local Typert registry: every method the current composition registers belongs
//! to a namespace, and namespaces that belong to DSH core services or LiveShare itself
//! are excluded. The owner still chooses which of the remaining methods one share
//! exposes; the catalog only states the offer, and never distinguishes read from write.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::units::u049d::ShareCapabilityGroup;

/// The catalog group type this module builds: one per included plugin or bundle.
pub type ShareablePluginCatalog = ShareCapabilityGroup;

/// Namespaces whose methods never enter the share catalog.
///
/// These are DSH core services, Session/Workspace plumbing, the plugin manager, and
/// LiveShare's own management Remote. A method that is not listed stays governed by the
/// existing share roles.
pub const EXCLUDED_SHARE_NAMESPACES: [&str; 25] = [
    "session",
    "workspace",
    "workspaceFiles",
    "terminal",
    "settings",
    "credentials",
    "account",
    "job",
    "goals",
    "schedule",
    "subagents",
    "userQuestions",
    "messageFeedback",
    "llm",
    "pluginManager",
    "pluginMarket",
    "pluginRegistryProbe",
    "directoryPicker",
    "fileUploads",
    "skills",
    "toolResults",
    "remoteAccess",
    "sessionFeedback",
    "sessionReferenceResolver",
    "agentPresets",
];

/// Liveshare's own management Remote, excluded alongside the core services.
pub const LIVESHARE_OWN_NAMESPACE: &str = "liveshareShares";

/// Whether one namespace never enters the share catalog.
pub fn is_excluded_share_namespace(namespace: &str) -> bool {
    EXCLUDED_SHARE_NAMESPACES.contains(&namespace) || namespace == LIVESHARE_OWN_NAMESPACE
}

/// Languages the owner-facing dialog can display.
pub const TITLE_LANGUAGES: [&str; 8] = ["en", "zh", "ja", "es", "fr", "de", "ru", "pt"];

/// What one package contributes to a catalog group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginMetadata {
    /// Package name parsed from the descriptor id, when the id names one.
    pub package: Option<String>,
    /// Localized plugin titles keyed by language.
    pub titles: Option<BTreeMap<String, String>>,
    /// Feature bundle that introduces this component; components of one bundle share a row.
    pub bundle: Option<String>,
    /// Whether the component belongs to a core profile bundle rather than an installable feature.
    pub core: Option<bool>,
}

/// Read one package's display metadata; injected so catalog tests need no installed package.
pub type PluginMetadataReader = dyn Fn(&str) -> PluginMetadata + Send + Sync;

/// Find one package directory by looking for its manifest under the resolver's search
/// paths.
///
/// The package entry itself may not exist on the source plane, so this looks only for
/// the manifest beside the package name rather than resolving the entry module. A
/// candidate whose manifest cannot be read, or whose `name` does not match exactly, is
/// not this package; the search continues.
pub fn package_root(package_name: &str, search_paths: &[impl AsRef<Path>]) -> Option<PathBuf> {
    for search_path in search_paths {
        let directory = search_path.as_ref().join(package_name);
        let manifest_path = directory.join("package.json");
        if !manifest_path.exists() {
            continue;
        }
        let name = fs::read_to_string(&manifest_path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|manifest| manifest.get("name")?.as_str().map(str::to_owned));
        if name.as_deref() == Some(package_name) {
            return Some(directory);
        }
    }
    None
}

/// Read a package's localized plugin titles.
///
/// One unreadable locale file does not hide the package's other names; a package with no
/// title in any language ships no titles at all.
pub fn read_titles(root: &Path) -> Option<BTreeMap<String, String>> {
    let mut titles = BTreeMap::new();
    for language in TITLE_LANGUAGES {
        let path = root.join("locale").join(format!("{language}.json"));
        if !path.exists() {
            continue;
        }
        let title = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|locale| {
                locale
                    .get("meta")?
                    .get("title")?
                    .as_str()
                    .map(str::to_owned)
            });
        if let Some(title) = title.filter(|title| !title.is_empty()) {
            titles.insert(language.to_owned(), title);
        }
    }
    if titles.is_empty() {
        None
    } else {
        Some(titles)
    }
}

/// Read one package's display metadata.
pub fn read_plugin_metadata(
    package_name: &str,
    search_paths: &[impl AsRef<Path>],
) -> PluginMetadata {
    let root = package_root(package_name, search_paths);
    let titles = root.as_deref().and_then(read_titles);
    PluginMetadata {
        package: Some(package_name.to_owned()),
        titles,
        ..PluginMetadata::default()
    }
}

/// One invocation descriptor of the host's local Typert registry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShareableEndpointDescriptor {
    /// Registration id; the part before `#` names the registering package.
    pub id: String,
    pub namespace: String,
    pub method: String,
    pub description: Option<String>,
}

/// The part of the host's local Typert registry this catalog reads.
pub trait ShareableEndpointRegistry: Send + Sync {
    /// Snapshot the host's local invocation descriptors.
    fn list(&self) -> Vec<ShareableEndpointDescriptor>;
}

struct CatalogGroup {
    metadata: PluginMetadata,
    endpoints: BTreeSet<String>,
    descriptions: BTreeMap<String, String>,
}

/// Build the catalog from the live local Typert registry.
///
/// One group per included namespace — or per introducing bundle, when the component
/// belongs to one — sorted by plugin and then endpoint. Components of a core bundle
/// never enter the catalog.
pub fn shareable_viewer_catalog(
    local: Option<&dyn ShareableEndpointRegistry>,
    read_metadata: &PluginMetadataReader,
) -> Vec<ShareablePluginCatalog> {
    let Some(local) = local else {
        return Vec::new();
    };
    let mut by_plugin: BTreeMap<String, CatalogGroup> = BTreeMap::new();
    for descriptor in local.list() {
        let namespace = descriptor.namespace.as_str();
        if namespace.is_empty()
            || descriptor.method.is_empty()
            || is_excluded_share_namespace(namespace)
        {
            continue;
        }
        let package_name = descriptor
            .id
            .find('#')
            .filter(|separator| *separator > 0)
            .map(|separator| &descriptor.id[..separator]);
        let metadata = package_name.map(read_metadata).unwrap_or_default();
        if metadata.core == Some(true) {
            continue;
        }
        let group_key = metadata
            .bundle
            .clone()
            .unwrap_or_else(|| namespace.to_owned());
        let group = by_plugin.entry(group_key).or_insert_with(|| CatalogGroup {
            metadata: metadata.clone(),
            endpoints: BTreeSet::new(),
            descriptions: BTreeMap::new(),
        });
        let endpoint = format!("{namespace}/{}", descriptor.method);
        group.endpoints.insert(endpoint.clone());
        if let Some(description) = descriptor
            .description
            .as_deref()
            .filter(|description| !description.is_empty())
        {
            group.descriptions.insert(endpoint, description.to_owned());
        }
    }
    by_plugin
        .into_iter()
        .map(|(plugin, group)| ShareCapabilityGroup {
            plugin,
            package: group.metadata.package,
            titles: group.metadata.titles,
            endpoints: group.endpoints.into_iter().collect(),
            descriptions: if group.descriptions.is_empty() {
                None
            } else {
                Some(group.descriptions)
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Registry(Vec<ShareableEndpointDescriptor>);
    impl ShareableEndpointRegistry for Registry {
        fn list(&self) -> Vec<ShareableEndpointDescriptor> {
            self.0.clone()
        }
    }

    fn descriptor(id: &str, namespace: &str, method: &str) -> ShareableEndpointDescriptor {
        ShareableEndpointDescriptor {
            id: id.to_owned(),
            namespace: namespace.to_owned(),
            method: method.to_owned(),
            description: None,
        }
    }

    fn no_metadata() -> Box<PluginMetadataReader> {
        Box::new(|_| PluginMetadata::default())
    }

    #[test]
    fn core_namespaces_never_enter_the_catalog() {
        let registry = Registry(vec![
            descriptor("pkg#1", "session", "prompt"),
            descriptor("pkg#2", "liveshareShares", "create"),
            descriptor("pkg#3", "pluginManager", "list"),
        ]);
        assert!(shareable_viewer_catalog(Some(&registry), &no_metadata()).is_empty());
    }

    #[test]
    fn endpoints_group_by_namespace_sorted() {
        let registry = Registry(vec![
            descriptor("pkg#a", "zeta", "b"),
            descriptor("pkg#a", "zeta", "a"),
            descriptor("pkg#b", "alpha", "m"),
        ]);
        let catalog = shareable_viewer_catalog(Some(&registry), &no_metadata());
        assert_eq!(catalog.len(), 2);
        assert_eq!(catalog[0].plugin, "alpha");
        assert_eq!(catalog[1].plugin, "zeta");
        assert_eq!(catalog[1].endpoints, vec!["zeta/a", "zeta/b"]);
    }

    #[test]
    fn bundle_components_share_one_row_and_core_components_are_excluded() {
        let registry = Registry(vec![
            descriptor("@deepseek-ai/dsh-component#x", "comp", "run"),
            descriptor("@deepseek-ai/dsh-core#y", "coreplug", "run"),
        ]);
        let reader = Box::new(|package: &str| {
            if package == "@deepseek-ai/dsh-component" {
                PluginMetadata {
                    package: Some(package.to_owned()),
                    bundle: Some("@deepseek-ai/dsh-feature-bundle".to_owned()),
                    ..PluginMetadata::default()
                }
            } else {
                PluginMetadata {
                    package: Some(package.to_owned()),
                    core: Some(true),
                    ..PluginMetadata::default()
                }
            }
        });
        let catalog = shareable_viewer_catalog(Some(&registry), &reader);
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog[0].plugin, "@deepseek-ai/dsh-feature-bundle");
        assert_eq!(catalog[0].endpoints, vec!["comp/run"]);
    }

    #[test]
    fn descriptions_are_indexed_per_endpoint() {
        let mut with_description = descriptor("pkg#1", "plug", "run");
        with_description.description = Some("Run it.".to_owned());
        let registry = Registry(vec![with_description, descriptor("pkg#1", "plug", "stop")]);
        let catalog = shareable_viewer_catalog(Some(&registry), &no_metadata());
        let descriptions = catalog[0].descriptions.as_ref().unwrap();
        assert_eq!(descriptions.len(), 1);
        assert_eq!(
            descriptions.get("plug/run").map(String::as_str),
            Some("Run it.")
        );
    }

    #[test]
    fn no_registry_means_no_catalog() {
        assert!(shareable_viewer_catalog(None, &no_metadata()).is_empty());
    }

    #[test]
    fn package_root_requires_a_matching_manifest_name() {
        let root =
            std::env::temp_dir().join(format!("liveshare-catalog-test-{}", std::process::id()));
        let search = root.join("node_modules");
        let package_dir = search.join("@deepseek-ai/dsh-demo");
        fs::create_dir_all(&package_dir).unwrap();
        fs::write(
            package_dir.join("package.json"),
            r#"{"name":"@deepseek-ai/dsh-demo"}"#,
        )
        .unwrap();
        assert_eq!(
            package_root("@deepseek-ai/dsh-demo", &[&search]),
            Some(package_dir.clone())
        );
        assert_eq!(package_root("@deepseek-ai/dsh-other", &[&search]), None);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn titles_read_only_nonempty_meta_titles() {
        let root =
            std::env::temp_dir().join(format!("liveshare-titles-test-{}", std::process::id()));
        fs::create_dir_all(root.join("locale")).unwrap();
        fs::write(root.join("locale/en.json"), r#"{"meta":{"title":"Demo"}}"#).unwrap();
        fs::write(root.join("locale/zh.json"), r#"{"meta":{"title":""}}"#).unwrap();
        fs::write(root.join("locale/ja.json"), "not json").unwrap();
        let titles = read_titles(&root).unwrap();
        assert_eq!(titles.len(), 1);
        assert_eq!(titles.get("en").map(String::as_str), Some("Demo"));
        fs::remove_dir_all(&root).ok();
    }
}
