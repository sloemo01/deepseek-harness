//! Package metadata resolved through one runtime interception.

use super::legacy_links::real_module_file;
use super::resolver::{
    ResolutionError, RuntimeInterception, WorkerResolutionRegistration, bare_package_name,
    file_url_to_path, install_runtime_interception, native_package_dir, register_worker_resolution,
    resolve_native_esm,
};
use crate::units::u093a::profile::RuntimeResolution;
use dsh_cordis::{Context, ContextError, Plugin};
use dsh_prelude::{anyhow, async_trait};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Literal text or translations indexed by lowercase language id, with required English fallback.
///
/// This mirrors `PluginLocalizedMeta`'s `LocalizedText` wire shape from the
/// package-manifest crate. The dependency edge cannot be added without a shared
/// lockfile update, so the migration unit keeps the small serializable vocabulary
/// local until integration reconciles the crates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LocalizedText {
    Literal(String),
    Translations(HashMap<String, String>),
}

impl LocalizedText {
    /// Resolve a locale with exact-match then English fallback behavior.
    pub fn resolve(&self, locale: &str) -> Option<&str> {
        match self {
            Self::Literal(text) => Some(text),
            Self::Translations(map) => map
                .get(locale)
                .or_else(|| map.get("en"))
                .map(String::as_str),
        }
    }
}

/// Validated plugin display fields and diagnostics from exported locales,
/// manifests, or icon files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginLocalizedMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<LocalizedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Maximum raw icon bytes admitted to plugin metadata.
const MAX_ICON_BYTES: u64 = 256 * 1024;

/// The package that owns a resolved module.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginPackage {
    /// Manifest package name.
    pub name: String,
    /// Manifest version when declared.
    pub version: Option<String>,
    /// Absolute package directory.
    pub dir: PathBuf,
    /// Absolute package.json path.
    pub manifest_path: PathBuf,
    /// Parsed manifest shared by metadata readers.
    pub manifest: Map<String, Value>,
}

/// Optional runtime interception installed and owned by [`PluginPackages`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginPackagesConfig {
    /// Complete package table; omit it to expose native package lookup only.
    pub resolution: Option<RuntimeResolution>,
}

/// Read one selected package manifest without loading its module entry.
///
/// Missing manifests produce `None`; unreadable or malformed JSON is a typed
/// resolver error, matching the synchronous exception surface of the source.
pub fn read_package(
    dir: impl AsRef<Path>,
    fallback_name: &str,
) -> Result<Option<PluginPackage>, ResolutionError> {
    let dir = dir.as_ref();
    let manifest_path = dir.join("package.json");
    if !manifest_path.is_file() {
        return Ok(None);
    }
    let contents = fs::read_to_string(&manifest_path).map_err(|error| {
        ResolutionError::new(
            "ERR_INVALID_PACKAGE_CONFIG",
            format!(
                "Invalid package config {}: {error}",
                path_text(&manifest_path)
            ),
        )
        .with_path(&manifest_path)
    })?;
    let parsed = serde_json::from_str::<Value>(&contents).map_err(|error| {
        ResolutionError::new(
            "ERR_INVALID_PACKAGE_CONFIG",
            format!(
                "Invalid package config {}: {error}",
                path_text(&manifest_path)
            ),
        )
        .with_path(&manifest_path)
    })?;
    let Some(manifest) = parsed.as_object().cloned() else {
        return Err(ResolutionError::new(
            "ERR_INVALID_PACKAGE_CONFIG",
            format!(
                "Invalid package config {}: manifest must be an object",
                path_text(&manifest_path)
            ),
        )
        .with_path(&manifest_path));
    };
    let name = manifest
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(fallback_name)
        .to_owned();
    let version = manifest
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok(Some(PluginPackage {
        name,
        version,
        dir: dir.to_path_buf(),
        manifest_path,
        manifest,
    }))
}

/// Locate a package through Node's ordinary ancestor node_modules order.
pub fn package_dir_from_parent(name: &str, parent_url: &str) -> Option<PathBuf> {
    let parent = file_url_to_path(parent_url).ok()?;
    native_package_dir(&parent, name)
}

/// Package lookup shared by metadata consumers in one profile process.
pub struct PluginPackages {
    packages: Mutex<HashMap<String, Option<PluginPackage>>>,
    interception: Option<RuntimeInterception>,
    worker_registration: Mutex<Option<WorkerResolutionRegistration>>,
    current: Mutex<Option<RuntimeResolution>>,
}

impl std::fmt::Debug for PluginPackages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginPackages")
            .field("has_interception", &self.interception.is_some())
            .field(
                "resolution",
                &self.current.lock().expect("packages poisoned"),
            )
            .finish()
    }
}

impl PluginPackages {
    /// Construct the service. A supplied complete package table is installed and
    /// published to subsequently bootstrapped Harness workers.
    pub fn new(config: PluginPackagesConfig) -> Self {
        let Some(resolution) = config.resolution else {
            return Self {
                packages: Mutex::new(HashMap::new()),
                interception: None,
                worker_registration: Mutex::new(None),
                current: Mutex::new(None),
            };
        };
        let interception = install_runtime_interception(resolution.clone());
        let registration = register_worker_resolution(resolution.clone());
        Self {
            packages: Mutex::new(HashMap::new()),
            interception: Some(interception),
            worker_registration: Mutex::new(Some(registration)),
            current: Mutex::new(Some(resolution)),
        }
    }

    /// Construct and provide this service on a Cordis context, registering the
    /// same teardown effect as the TypeScript service constructor.
    pub fn install(ctx: &Context, config: PluginPackagesConfig) -> Result<Arc<Self>, ContextError> {
        let service = Arc::new(Self::new(config));
        ctx.provide("pluginPackages", service.clone())?;
        let shutdown = service.clone();
        ctx.effect(move || async move { shutdown.shutdown() })?;
        Ok(service)
    }

    /// Undo process/worker publication. Context teardown invokes this through
    /// its effect; direct owners may invoke it as well. It is idempotent.
    pub fn shutdown(&self) {
        if let Some(registration) = self
            .worker_registration
            .lock()
            .expect("packages poisoned")
            .take()
        {
            registration.dispose();
        }
        if let Some(interception) = &self.interception {
            interception.dispose();
        }
    }

    /// The published runtime resolution, or `None` when packages resolve natively.
    pub fn resolution(&self) -> Option<RuntimeResolution> {
        self.current.lock().expect("packages poisoned").clone()
    }

    /// Publish a complete successor generation for this process and subsequently
    /// created workers, invalidating all package metadata caches atomically.
    pub fn replace(&self, successor: RuntimeResolution) -> Result<(), String> {
        let Some(interception) = &self.interception else {
            return Err("plugin-packages: runtime resolution is not installed".to_owned());
        };
        interception
            .replace(successor.clone())
            .map_err(|error| error.to_string())?;
        *self.current.lock().expect("packages poisoned") = Some(successor.clone());
        self.packages.lock().expect("packages poisoned").clear();
        if let Some(registration) = self
            .worker_registration
            .lock()
            .expect("packages poisoned")
            .take()
        {
            registration.dispose();
        }
        *self.worker_registration.lock().expect("packages poisoned") =
            Some(register_worker_resolution(successor));
        Ok(())
    }

    /// Publish the latest generation computed by the installed resolution.
    ///
    /// The recomputing `ProfileRuntimeResolution` class belongs to the adjacent
    /// profile-construction unit. This native service exposes the same failure
    /// for plain data here and [`Self::refresh_with`] for the integration hook
    /// once that recomputation surface exists.
    pub async fn refresh(&self) -> Result<(), String> {
        Err("plugin-packages: the installed runtime resolution cannot be recomputed".to_owned())
    }

    /// Refresh through a caller-supplied implementation of the adjacent profile
    /// resolution computation seam.
    pub async fn refresh_with<F, Fut>(&self, compute: F) -> Result<(), String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<RuntimeResolution, String>>,
    {
        if self.interception.is_none() {
            return Err(
                "plugin-packages: the installed runtime resolution cannot be recomputed".to_owned(),
            );
        }
        self.replace(compute().await?)
    }

    /// Locate the package named by a specifier without requiring a package export.
    pub fn package_of(
        &self,
        specifier: &str,
        parent_url: &str,
    ) -> Result<Option<PluginPackage>, ResolutionError> {
        let Some(name) = bare_package_name(specifier) else {
            return Ok(None);
        };
        let Some(dir) = (match &self.interception {
            None => package_dir_from_parent(&name, parent_url),
            Some(interception) => interception.package_dir(&name, parent_url),
        }) else {
            return Ok(None);
        };
        let key = format!(
            "{{\"dir\":{},\"name\":{}}}",
            serde_json::to_string(&path_text(&dir)).unwrap_or_default(),
            serde_json::to_string(&name).unwrap_or_default()
        );
        if let Some(cached) = self
            .packages
            .lock()
            .expect("packages poisoned")
            .get(&key)
            .cloned()
        {
            return Ok(cached);
        }
        let package = read_package(&dir, &name)?;
        self.packages
            .lock()
            .expect("packages poisoned")
            .insert(key, package.clone());
        Ok(package)
    }

    /// Read display metadata without loading or activating the target plugin.
    pub fn meta_of(&self, specifier: &str, parent_url: &str) -> Option<PluginLocalizedMeta> {
        read_plugin_meta(specifier, parent_url, |resource, parent| {
            self.resolve_resource(resource, parent)
        })
    }

    fn resolve_resource(
        &self,
        specifier: &str,
        parent_url: &str,
    ) -> Result<PathBuf, ResolutionError> {
        let conditions: BTreeSet<String> = ["node".to_owned(), "import".to_owned()]
            .into_iter()
            .collect();
        let result = match &self.interception {
            Some(interception) => interception.resolve_esm_with_conditions(
                specifier,
                parent_url,
                &conditions.iter().cloned().collect::<Vec<_>>(),
            )?,
            None => resolve_native_esm(specifier, parent_url, &conditions)?,
        };
        file_url_to_path(&result.url)
    }
}

impl Drop for PluginPackages {
    fn drop(&mut self) {
        if let Some(registration) = self
            .worker_registration
            .lock()
            .expect("packages poisoned")
            .take()
        {
            registration.dispose();
        }
        if let Some(interception) = &self.interception {
            interception.dispose();
        }
    }
}

/// Cordis plugin adapter for the service class shape used by the TypeScript host.
pub struct PluginPackagesPlugin {
    config: PluginPackagesConfig,
}

impl PluginPackagesPlugin {
    pub fn new(config: PluginPackagesConfig) -> Self {
        Self { config }
    }
}

#[async_trait]
impl Plugin for PluginPackagesPlugin {
    fn name(&self) -> &'static str {
        "pluginPackages"
    }

    async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
        PluginPackages::install(ctx, self.config.clone())?;
        Ok(())
    }
}

fn path_text(path: impl AsRef<Path>) -> String {
    path.as_ref().to_string_lossy().into_owned()
}

fn missing_resource(error: &ResolutionError) -> bool {
    matches!(
        error.code.as_str(),
        "ERR_PACKAGE_PATH_NOT_EXPORTED"
            | "ERR_MODULE_NOT_FOUND"
            | "MODULE_NOT_FOUND"
            | "ENOENT"
            | "ENOTDIR"
    )
}

fn optional_resource_path(
    specifier: &str,
    parent_url: &str,
    resolve: &dyn Fn(&str, &str) -> Result<PathBuf, ResolutionError>,
) -> Result<Option<PathBuf>, String> {
    match resolve(specifier, parent_url) {
        Ok(path) => Ok(Some(path)),
        Err(error) if missing_resource(&error) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn object_of<'a>(value: &'a Value, path: &str) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{path} must be an object"))
}

fn text_of(value: Option<&Value>, path: &str) -> Result<Option<String>, String> {
    let Some(value) = value else { return Ok(None) };
    match value.as_str() {
        Some(text) if !text.trim().is_empty() => Ok(Some(text.to_owned())),
        _ => Err(format!("{path} must be a non-empty string")),
    }
}

fn read_object(file: &Path) -> Result<Map<String, Value>, String> {
    let contents =
        fs::read_to_string(file).map_err(|error| format!("{}: {error}", path_text(file)))?;
    let parsed = serde_json::from_str::<Value>(&contents)
        .map_err(|error| format!("{}: {error}", path_text(file)))?;
    object_of(&parsed, &path_text(file)).cloned()
}

fn fallback_text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

fn valid_language_id(language: &str) -> bool {
    let mut parts = language.split('-');
    let Some(first) = parts.next() else {
        return false;
    };
    if !(2..=8).contains(&first.len()) || !first.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    parts.all(|part| {
        (1..=8).contains(&part.len()) && part.chars().all(|c| c.is_ascii_alphanumeric())
    })
}

type DisplayFields = BTreeMap<String, Option<String>>;

fn display_value(fields: &DisplayFields, field: &str) -> Option<String> {
    fields.get(field).cloned().flatten()
}

fn dictionaries_of(
    english_path: &Path,
    specifier: &str,
    parent_url: &str,
    resolve: &dyn Fn(&str, &str) -> Result<PathBuf, ResolutionError>,
) -> Result<BTreeMap<String, DisplayFields>, String> {
    let mut dictionaries = BTreeMap::new();
    let directory = english_path
        .parent()
        .ok_or_else(|| format!("{}: locale file has no directory", path_text(english_path)))?;
    let mut entries = fs::read_dir(directory)
        .map_err(|error| format!("{}: {error}", path_text(directory)))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("{}: {error}", path_text(directory)))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let filename = entry.file_name().to_string_lossy().into_owned();
        if !filename.ends_with(".json") {
            continue;
        }
        let language = &filename[..filename.len() - 5];
        let resource = format!("{specifier}/locale/{filename}");
        if !valid_language_id(language) {
            return Err(format!("{resource} must use a language id as its filename"));
        }
        let id = language.to_lowercase();
        if dictionaries.contains_key(&id) {
            return Err(format!("{resource} duplicates locale {id}"));
        }
        let file = resolve(&resource, parent_url).map_err(|error| error.to_string())?;
        if file.parent() != english_path.parent() {
            return Err(format!(
                "{resource}: {} must share the English locale directory {}",
                path_text(&file),
                path_text(directory)
            ));
        }
        let parsed = read_object(&file)?;
        let empty = Value::Object(Map::new());
        let meta = if let Some(meta) = parsed.get("meta") {
            object_of(meta, &format!("{}: meta", path_text(&file)))?
        } else {
            object_of(&empty, &format!("{}: meta", path_text(&file)))?
        };
        dictionaries.insert(
            id,
            BTreeMap::from([
                (
                    "title".to_owned(),
                    text_of(
                        meta.get("title"),
                        &format!("{}: meta.title", path_text(&file)),
                    )?,
                ),
                (
                    "description".to_owned(),
                    text_of(
                        meta.get("description"),
                        &format!("{}: meta.description", path_text(&file)),
                    )?,
                ),
            ]),
        );
    }
    Ok(dictionaries)
}

fn localized_text(
    field: &str,
    dictionaries: &BTreeMap<String, DisplayFields>,
    fallback: Option<String>,
    final_fallback: &str,
) -> Option<LocalizedText> {
    let entries: Vec<(String, String)> = dictionaries
        .iter()
        .filter_map(|(language, fields)| {
            display_value(fields, field).map(|value| (language.clone(), value))
        })
        .collect();
    if entries.is_empty() {
        return fallback.map(LocalizedText::Literal);
    }
    let mut translations = HashMap::new();
    translations.insert(
        "en".to_owned(),
        fallback.unwrap_or_else(|| final_fallback.to_owned()),
    );
    for (language, value) in entries {
        translations.insert(language, value);
    }
    Some(LocalizedText::Translations(translations))
}

fn media_type(path: &Path) -> Option<&'static str> {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_lowercase)
        .as_deref()
    {
        Some("svg") => Some("image/svg+xml"),
        Some("png") => Some("image/png"),
        Some("jpg") | Some("jpeg") => Some("image/jpeg"),
        Some("webp") => Some("image/webp"),
        _ => None,
    }
}

fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::new();
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        output.push(TABLE[(first >> 2) as usize] as char);
        output.push(TABLE[(((first & 0x03) << 4) | (second >> 4)) as usize] as char);
        if chunk.len() > 1 {
            output.push(TABLE[(((second & 0x0f) << 2) | (third >> 6)) as usize] as char);
        } else {
            output.push('=');
        }
        if chunk.len() > 2 {
            output.push(TABLE[(third & 0x3f) as usize] as char);
        } else {
            output.push('=');
        }
    }
    output
}

/// Require an ancestor of the real file whose package.json names the owning package.
fn assert_package_owned(file: &Path, name: &str) -> Result<(), String> {
    let mut directory = file.parent().map(Path::to_path_buf).ok_or_else(|| {
        format!(
            "{}: icon must remain inside its package directory",
            path_text(file)
        )
    })?;
    loop {
        let manifest = directory.join("package.json");
        if manifest.is_file()
            && read_object(&manifest)
                .ok()
                .and_then(|manifest| {
                    manifest
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .as_deref()
                == Some(name)
        {
            return Ok(());
        }
        let Some(parent) = directory.parent().map(Path::to_path_buf) else {
            return Err(format!(
                "{}: icon must remain inside its package directory",
                path_text(file)
            ));
        };
        if parent == directory {
            return Err(format!(
                "{}: icon must remain inside its package directory",
                path_text(file)
            ));
        }
        directory = parent;
    }
}

fn icon_of(
    specifier: &str,
    package_name: &str,
    parent_url: &str,
    manifest_path: Option<&Path>,
    manifest_icon: Option<&Value>,
    resolve: &dyn Fn(&str, &str) -> Result<PathBuf, ResolutionError>,
) -> Result<Option<String>, String> {
    let icon = match manifest_path {
        Some(manifest_path) => text_of(
            manifest_icon,
            &format!("{}: icon", path_text(manifest_path)),
        )?,
        None => None,
    };
    let (target, label) = if let (Some(manifest_path), Some(icon)) = (manifest_path, icon) {
        let icon_path = Path::new(&icon);
        if icon_path.is_absolute()
            || icon.contains(':')
            || (cfg!(windows) && icon.len() >= 2 && icon.as_bytes()[1] == b':')
        {
            return Err(format!(
                "{}: icon must be a relative file path",
                path_text(manifest_path)
            ));
        }
        let root =
            fs::canonicalize(manifest_path.parent().ok_or_else(|| {
                format!("{}: manifest has no directory", path_text(manifest_path))
            })?)
            .map_err(|error| format!("{}: {error}", path_text(manifest_path)))?;
        let target = root.join(icon_path);
        let real = real_module_file(&target)
            .map_err(|error| format!("{}: {error}", path_text(&target)))?;
        if real.strip_prefix(&root).is_err() {
            return Err(format!(
                "{}: icon must remain inside its manifest directory",
                path_text(manifest_path)
            ));
        }
        (target, path_text(manifest_path))
    } else {
        let resource = format!("{specifier}/icon");
        let Some(exported) = optional_resource_path(&resource, parent_url, resolve)? else {
            return Ok(None);
        };
        let real = real_module_file(&exported)
            .map_err(|error| format!("{}: {error}", path_text(&exported)))?;
        assert_package_owned(&real, package_name)?;
        (exported.clone(), path_text(exported))
    };
    let Some(media) = media_type(&target) else {
        return Err(format!("{label}: icon must be SVG, PNG, JPEG, or WebP"));
    };
    let file = real_module_file(&target).map_err(|error| format!("{label}: {error}"))?;
    let metadata = fs::metadata(&file).map_err(|error| format!("{label}: {error}"))?;
    if !metadata.is_file() {
        return Err(format!("{label}: icon must be a regular file"));
    }
    if metadata.len() > MAX_ICON_BYTES {
        return Err(format!("{label}: icon exceeds 256 KiB"));
    }
    let bytes = fs::read(&file).map_err(|error| format!("{label}: {error}"))?;
    if bytes.len() as u64 > MAX_ICON_BYTES {
        return Err(format!("{label}: icon exceeds 256 KiB"));
    }
    Ok(Some(format!(
        "data:{media};base64,{}",
        encode_base64(&bytes)
    )))
}

fn metadata_error(specifier: &str, error: impl std::fmt::Display) -> PluginLocalizedMeta {
    PluginLocalizedMeta {
        title: None,
        description: None,
        icon: None,
        error: Some(format!("Plugin metadata for {specifier}: Error: {error}")),
    }
}

/// Read plugin locale JSON display text and icons without evaluating module entries.
fn read_plugin_meta(
    specifier: &str,
    parent_url: &str,
    resolve: impl Fn(&str, &str) -> Result<PathBuf, ResolutionError>,
) -> Option<PluginLocalizedMeta> {
    let package_name = bare_package_name(specifier)?;
    let resolve = &resolve;
    let english_resource = format!("{specifier}/locale/en.json");
    let english_path = match optional_resource_path(&english_resource, parent_url, resolve) {
        Ok(path) => path,
        Err(error) => return Some(metadata_error(specifier, error)),
    };
    let dictionaries = match english_path
        .as_ref()
        .map(|path| dictionaries_of(path, specifier, parent_url, resolve))
        .transpose()
    {
        Ok(dictionaries) => dictionaries.unwrap_or_default(),
        Err(error) => return Some(metadata_error(specifier, error)),
    };
    let manifest_resource = format!("{specifier}/package.json");
    let manifest_path = if package_name == specifier {
        match optional_resource_path(&manifest_resource, parent_url, resolve) {
            Ok(path) => path,
            Err(error) => return Some(metadata_error(specifier, error)),
        }
    } else {
        None
    };
    let manifest = match manifest_path
        .as_ref()
        .map(|path| read_object(path))
        .transpose()
    {
        Ok(manifest) => manifest,
        Err(error) => return Some(metadata_error(specifier, error)),
    };
    let title = localized_text(
        "title",
        &dictionaries,
        fallback_text(manifest.as_ref().and_then(|manifest| manifest.get("name"))),
        specifier,
    );
    let description = localized_text(
        "description",
        &dictionaries,
        fallback_text(
            manifest
                .as_ref()
                .and_then(|manifest| manifest.get("description")),
        ),
        "",
    );
    let icon_result = icon_of(
        specifier,
        &package_name,
        parent_url,
        manifest_path.as_deref(),
        manifest.as_ref().and_then(|manifest| manifest.get("icon")),
        resolve,
    );
    let icon = match icon_result {
        Ok(icon) => icon,
        Err(error) => {
            return Some(PluginLocalizedMeta {
                title,
                description,
                icon: None,
                error: Some(format!("Plugin metadata for {specifier}: Error: {error}")),
            });
        }
    };
    if title.is_none() && description.is_none() && icon.is_none() {
        return None;
    }
    Some(PluginLocalizedMeta {
        title,
        description,
        icon,
        error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u093d::resolver::path_to_file_url;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root() -> PathBuf {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "dsh-u093d-service-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn package_of_reads_manifest_once_per_package_and_reuses_subpaths() {
        let root = temp_root();
        let package = root.join("node_modules/@scope/metadata");
        write(
            &package.join("package.json"),
            r#"{"name":"@scope/metadata","version":"1.2.3"}"#,
        );
        let parent = path_to_file_url(root.join("entry.mjs"));
        let service = PluginPackages::new(PluginPackagesConfig::default());
        let first = service
            .package_of("@scope/metadata/subpath", &parent)
            .unwrap()
            .unwrap();
        let second = service
            .package_of("@scope/metadata", &parent)
            .unwrap()
            .unwrap();
        assert_eq!(first, second);
        assert_eq!(first.version.as_deref(), Some("1.2.3"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn metadata_reads_exported_and_manifest_icons_without_executing_entries() {
        let root = temp_root();
        let package = root.join("node_modules/iconized");
        write(
            &package.join("package.json"),
            r#"{"name":"iconized","exports":{"./package.json":"./package.json","./icon":"./icon.svg"}}"#,
        );
        write(&package.join("icon.svg"), "<svg/>");
        let parent = path_to_file_url(root.join("entry.mjs"));
        let service = PluginPackages::new(PluginPackagesConfig::default());
        let meta = service.meta_of("iconized", &parent).unwrap();
        assert_eq!(
            meta.icon.as_deref(),
            Some("data:image/svg+xml;base64,PHN2Zy8+")
        );
        fs::remove_dir_all(&root).ok();

        let root = temp_root();
        let package = root.join("node_modules/legacy-iconized");
        write(
            &package.join("package.json"),
            r#"{"name":"legacy-iconized","icon":"legacy.svg","exports":{"./package.json":"./package.json"}}"#,
        );
        write(&package.join("legacy.svg"), "legacy");
        let parent = path_to_file_url(root.join("entry.mjs"));
        let service = PluginPackages::new(PluginPackagesConfig::default());
        let meta = service.meta_of("legacy-iconized", &parent).unwrap();
        assert_eq!(
            meta.icon.as_deref(),
            Some("data:image/svg+xml;base64,bGVnYWN5")
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn localized_metadata_reads_exported_locale_resources() {
        let root = temp_root();
        let package = root.join("node_modules/localized");
        write(
            &package.join("package.json"),
            r#"{"name":"localized","exports":{"./private":"./index.js","./private/locale/*.json":"./locale/*.json"}}"#,
        );
        write(
            &package.join("index.js"),
            "throw new Error('must not execute')\n",
        );
        write(
            &package.join("locale/en.json"),
            r#"{"meta":{"title":"Local plugin"}}"#,
        );
        write(
            &package.join("locale/zh.json"),
            r#"{"meta":{"title":"本地插件"}}"#,
        );
        let parent = path_to_file_url(root.join("entry.mjs"));
        let service = PluginPackages::new(PluginPackagesConfig::default());
        let resolved = service.resolve_resource("localized/private/locale/en.json", &parent);
        assert!(resolved.is_ok(), "resource resolution failed: {resolved:?}");
        let meta = service.meta_of("localized/private", &parent).unwrap();
        let Some(LocalizedText::Translations(title)) = meta.title else {
            panic!("expected translations")
        };
        assert_eq!(title.get("en").map(String::as_str), Some("Local plugin"));
        assert_eq!(title.get("zh").map(String::as_str), Some("本地插件"));
        fs::remove_dir_all(root).ok();
    }
}
