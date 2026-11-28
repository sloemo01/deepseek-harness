//! Node internal module surfaces consumed by vendored loader and HMR code.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use dsh_prelude::async_trait;
use serde_json::Value;

use super::super::error::{NodeError, not_available_error};

/// Node ESM `LoadCache` face. The worker creates no ES module jobs, so newly
/// constructed instances are empty; mutation remains available because HMR
/// replaces/restores the object members it owns.
#[derive(Debug, Clone, Default)]
pub struct LoadCache {
    entries: BTreeMap<String, Value>,
}

impl LoadCache {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries.get(key)
    }
    pub fn set(&mut self, key: impl Into<String>, value: Value) {
        self.entries.insert(key.into(), value);
    }
    pub fn delete(&mut self, key: &str) -> bool {
        self.entries.remove(key).is_some()
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Node ESM `ResolveCache` face.
#[derive(Debug, Clone, Default)]
pub struct ResolveCache {
    entries: BTreeMap<String, String>,
}

impl ResolveCache {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.entries.insert(key.into(), value.into());
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// One module request in Node's v2 loader signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleRequest {
    pub specifier: String,
    pub attributes: Option<HashMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub url: String,
    pub format: String,
}

/// Worker module-loader operations a cascaded loader delegates to.
#[async_trait]
pub trait CascadedLoaderSource: Send + Sync {
    async fn import(&self, specifier: &str, parent_url: Option<&str>) -> Result<Value, NodeError>;
    fn resolve_sync(
        &self,
        specifier: &str,
        parent_url: Option<&str>,
    ) -> Result<Resolution, NodeError>;
}

/// Cascaded loader members provided in the worker.
pub struct CascadedLoader {
    pub load_cache: LoadCache,
    source: Arc<dyn CascadedLoaderSource>,
}

impl CascadedLoader {
    pub fn resolve_sync(
        &self,
        parent_url: Option<&str>,
        request: &ModuleRequest,
    ) -> Result<Resolution, NodeError> {
        self.source
            .resolve_sync(&request.specifier, parent_url)
            .map_err(esm_resolution_error)
    }

    pub async fn import(
        &self,
        specifier: &str,
        parent_url: Option<&str>,
        _import_attributes: Option<&HashMap<String, String>>,
    ) -> Result<Value, NodeError> {
        self.source.import(specifier, parent_url).await
    }

    pub fn get_or_create_module_job(&self) -> Result<(), NodeError> {
        Err(not_available_error(
            "internal/modules/esm/loader",
            "getOrCreateModuleJob",
        ))
    }
}

/// Translate a worker resolution failure into Node's ESM resolver code.
pub fn esm_resolution_error(mut error: NodeError) -> NodeError {
    if error.code.as_deref() == Some("MODULE_NOT_FOUND") {
        error.code = Some("ERR_MODULE_NOT_FOUND".into());
    }
    error
}

/// Build the cascaded loader for one worker module loader.
pub fn create_cascaded_loader(source: Arc<dyn CascadedLoaderSource>) -> CascadedLoader {
    CascadedLoader {
        load_cache: LoadCache::new(),
        source,
    }
}

/// `Module` with the static members HMR reads and replaces.
pub struct CjsModuleSurface {
    /// Empty: the worker loader keeps its own resolution cache.
    pub path_cache: HashMap<String, String>,
}

impl CjsModuleSurface {
    pub fn new() -> Self {
        Self {
            path_cache: HashMap::new(),
        }
    }
    pub fn construct() -> Result<Self, NodeError> {
        Err(not_available_error("internal/modules/cjs/loader", "Module"))
    }
    pub fn resolve_filename(&self) -> Result<String, NodeError> {
        Err(not_available_error(
            "internal/modules/cjs/loader",
            "Module._resolveFilename",
        ))
    }
    pub fn load(&self) -> Result<Value, NodeError> {
        Err(not_available_error(
            "internal/modules/cjs/loader",
            "Module._load",
        ))
    }
}

impl Default for CjsModuleSurface {
    fn default() -> Self {
        Self::new()
    }
}

/// `internal/modules/package_json_reader` with the member HMR replaces.
pub struct PackageJsonReader;

impl PackageJsonReader {
    pub fn get_nearest_parent_package_json(&self) -> Result<String, NodeError> {
        Err(not_available_error(
            "internal/modules/package_json_reader",
            "getNearestParentPackageJSON",
        ))
    }
}

/// `internalBinding('modules')` members HMR replaces.
pub struct ModulesBinding;

impl ModulesBinding {
    pub fn read_package_json(&self) -> Result<Value, NodeError> {
        Err(not_available_error(
            "internalBinding(\"modules\")",
            "readPackageJSON",
        ))
    }
    pub fn get_package_scope_config(&self) -> Result<Value, NodeError> {
        Err(not_available_error(
            "internalBinding(\"modules\")",
            "getPackageScopeConfig",
        ))
    }
    pub fn get_package_type(&self) -> Result<String, NodeError> {
        Err(not_available_error(
            "internalBinding(\"modules\")",
            "getPackageType",
        ))
    }
}

/// `internal/bootstrap/realm`: only the `modules` binding is provided.
pub struct RealmSurface;

impl RealmSurface {
    pub fn internal_binding(&self, name: &str) -> Result<ModulesBinding, NodeError> {
        if name == "modules" {
            Ok(ModulesBinding)
        } else {
            Err(not_available_error(
                "internal/bootstrap/realm",
                &format!(
                    "internalBinding({})",
                    serde_json::to_string(name).unwrap_or_else(|_| "\"<invalid>\"".into())
                ),
            ))
        }
    }
}

/// Internal module objects answered by `node-addon-require-builtin`.
pub enum InternalModuleSurface {
    EsmLoader,
    EsmModuleMap {
        load_cache: LoadCache,
        resolve_cache: ResolveCache,
    },
    CjsLoader(CjsModuleSurface),
    PackageJsonReader(PackageJsonReader),
    Realm(RealmSurface),
}

/// The exact Node internal module ids the worker provides. The cascaded-loader
/// member itself is created per mounted module loader; this surface identifies
/// the module object and supplies its static peers.
pub fn internal_module(module_id: &str) -> Option<InternalModuleSurface> {
    match module_id {
        "internal/modules/esm/loader" => Some(InternalModuleSurface::EsmLoader),
        "internal/modules/esm/module_map" => Some(InternalModuleSurface::EsmModuleMap {
            load_cache: LoadCache::new(),
            resolve_cache: ResolveCache::new(),
        }),
        "internal/modules/cjs/loader" => {
            Some(InternalModuleSurface::CjsLoader(CjsModuleSurface::new()))
        }
        "internal/modules/package_json_reader" => {
            Some(InternalModuleSurface::PackageJsonReader(PackageJsonReader))
        }
        "internal/bootstrap/realm" => Some(InternalModuleSurface::Realm(RealmSurface)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Source;
    #[async_trait]
    impl CascadedLoaderSource for Source {
        async fn import(
            &self,
            specifier: &str,
            _parent_url: Option<&str>,
        ) -> Result<Value, NodeError> {
            Ok(Value::String(specifier.into()))
        }
        fn resolve_sync(
            &self,
            specifier: &str,
            _parent_url: Option<&str>,
        ) -> Result<Resolution, NodeError> {
            if specifier == "missing" {
                Err(NodeError::new("Cannot find module 'missing'").with_code("MODULE_NOT_FOUND"))
            } else {
                Ok(Resolution {
                    url: format!("file:///{specifier}"),
                    format: "commonjs".into(),
                })
            }
        }
    }

    #[test]
    fn cascaded_loader_delegates_and_translates_codes() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let loader = create_cascaded_loader(Arc::new(Source));
            assert!(loader.load_cache.is_empty());
            let hit = loader
                .resolve_sync(
                    None,
                    &ModuleRequest {
                        specifier: "x".into(),
                        attributes: None,
                    },
                )
                .unwrap();
            assert_eq!(hit.url, "file:///x");
            let miss = loader
                .resolve_sync(
                    None,
                    &ModuleRequest {
                        specifier: "missing".into(),
                        attributes: None,
                    },
                )
                .unwrap_err();
            assert_eq!(miss.code.as_deref(), Some("ERR_MODULE_NOT_FOUND"));
            assert_eq!(loader.import("x", None, None).await.unwrap(), "x");
        });
    }

    #[test]
    fn internal_ids_are_exact() {
        assert!(internal_module("internal/modules/esm/module_map").is_some());
        assert!(internal_module("internal/modules/esm/loader").is_some());
        assert!(internal_module("internal/modules/cjs/loader").is_some());
        assert!(internal_module("internal/modules/package_json_reader").is_some());
        assert!(internal_module("internal/bootstrap/realm").is_some());
        assert!(internal_module("internal/fs").is_none());
    }
}
