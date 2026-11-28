//! Locate LibreOffice Kit and its engine packages without module hooks.

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Engine package lookup callback. The Ok value is the absolute `package.json` path.
pub type EnginePackageResolver =
    Arc<dyn Fn(&str) -> Result<String, EnginePackageError> + Send + Sync>;

/// Consumer-supplied Kit entry lookup. The error is treated as an absent Kit.
pub type KitEntryLookup = Box<dyn FnOnce() -> Result<String, String> + Send>;

/// Kit module location for a consumer that imports Kit at run time.
#[derive(Clone)]
pub enum KitModuleResolution {
    Available {
        entry: String,
        resolve_engine_package: EnginePackageResolver,
    },
    Missing {
        error: String,
    },
}

/// Node-style package resolution failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnginePackageError {
    pub code: Option<String>,
    pub message: String,
}

impl EnginePackageError {
    fn module_not_found(name: &str) -> Self {
        Self {
            code: Some("MODULE_NOT_FOUND".to_owned()),
            message: format!("Cannot find module '{name}/package.json'"),
        }
    }

    fn invalid_entry(entry: &str) -> Self {
        Self {
            code: None,
            message: format!("The LibreOffice Kit entry cannot be used for resolution: {entry}"),
        }
    }

    fn invalid_package_config(cause: &str) -> Self {
        Self {
            code: Some("ERR_INVALID_PACKAGE_CONFIG".to_owned()),
            message: format!("Invalid package config: {cause}"),
        }
    }

    fn incomplete(name: &str, cause: &str) -> Self {
        Self {
            code: None,
            message: format!(
                "Installed LibreOfficeKit package is incomplete: {name}. Reinstall the package. ({cause})"
            ),
        }
    }
}

impl std::fmt::Display for EnginePackageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for EnginePackageError {}

enum EntryLookup {
    Found { entry: String },
    Missing { error: String },
}

fn lookup_entry(lookup_kit_entry: KitEntryLookup) -> EntryLookup {
    match lookup_kit_entry() {
        Ok(entry) => EntryLookup::Found { entry },
        Err(error) => EntryLookup::Missing { error },
    }
}

/// Locate Kit for a consumer that loads it dynamically.
pub fn resolve_kit_module(lookup_kit_entry: KitEntryLookup) -> KitModuleResolution {
    match lookup_entry(lookup_kit_entry) {
        EntryLookup::Missing { error } => KitModuleResolution::Missing { error },
        EntryLookup::Found { entry } => KitModuleResolution::Available {
            resolve_engine_package: create_engine_package_resolver(entry.clone()),
            entry,
        },
    }
}

fn percent_decode(input: &str) -> Result<String, ()> {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(());
            }
            let hex = input.get(index + 1..index + 3).ok_or(())?;
            output.push(u8::from_str_radix(hex, 16).map_err(|_| ())?);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).map_err(|_| ())
}

fn entry_path(kit_entry: &str) -> Result<PathBuf, EnginePackageError> {
    if let Some(rest) = kit_entry.strip_prefix("file://") {
        let without_authority = if rest.starts_with('/') {
            rest
        } else if let Some((authority, _path)) = rest.split_once('/') {
            if authority != "localhost" && !authority.is_empty() {
                return Err(EnginePackageError::invalid_entry(kit_entry));
            }
            &rest[authority.len()..]
        } else {
            return Err(EnginePackageError::invalid_entry(kit_entry));
        };
        let decoded = percent_decode(without_authority)
            .map_err(|_| EnginePackageError::invalid_entry(kit_entry))?;
        #[cfg(windows)]
        let decoded = decoded
            .strip_prefix('/')
            .filter(|rest| rest.as_bytes().get(1) == Some(&b':'))
            .unwrap_or(&decoded)
            .replace('/', "\\");
        return Ok(PathBuf::from(decoded));
    }
    if kit_entry.starts_with("file:") {
        return Err(EnginePackageError::invalid_entry(kit_entry));
    }
    let path = PathBuf::from(kit_entry);
    if path.as_os_str().is_empty() {
        Err(EnginePackageError::invalid_entry(kit_entry))
    } else {
        Ok(path)
    }
}

fn node_modules_dirs(mut path: PathBuf) -> Vec<PathBuf> {
    // The Kit entry is a file URL/path, so resolution starts at its containing directory.
    path.pop();
    let mut result = Vec::new();
    loop {
        if path.file_name().is_none_or(|name| name != "node_modules") {
            result.push(path.join("node_modules"));
        }
        if !path.pop() {
            break;
        }
    }
    result
}

fn package_exists(directory: &Path, name: &str) -> bool {
    directory.join(name).symlink_metadata().is_ok()
}

fn package_manifest(directory: &Path, name: &str) -> Option<PathBuf> {
    let manifest = directory.join(name).join("package.json");
    manifest.is_file().then_some(manifest)
}

/// Anchor engine resolution to the Kit entry actually used by the consumer.
///
/// Native paths map the first ASAR segment to its unpacked copy; WASM and paths outside archives
/// stay unchanged. Absent packages produce a `MODULE_NOT_FOUND`-coded error; installed packages
/// without a resolvable manifest produce the incomplete-installation diagnostic.
pub fn create_engine_package_resolver(kit_entry: impl Into<String>) -> EnginePackageResolver {
    let kit_entry = kit_entry.into();
    Arc::new(move |name| {
        let entry = entry_path(&kit_entry)?;
        let roots = node_modules_dirs(entry);
        let mut installed = false;
        for root in &roots {
            if package_exists(root, name) {
                installed = true;
                if let Some(manifest) = package_manifest(root, name) {
                    // Node validates the nearest package configuration while resolving any package
                    // subpath. Invalid JSON is a resolution error, not an incomplete installation.
                    let text = std::fs::read_to_string(&manifest).map_err(|error| {
                        EnginePackageError::invalid_package_config(&error.to_string())
                    })?;
                    dsh_prelude::serde_json::from_str::<dsh_prelude::serde_json::Value>(&text)
                        .map_err(|error| {
                            EnginePackageError::invalid_package_config(&error.to_string())
                        })?;
                    let manifest = manifest.canonicalize().unwrap_or(manifest);
                    let manifest = manifest.to_string_lossy().into_owned();
                    return Ok(if name == "@deepseek-ai/libreoffice-kit-wasm" {
                        manifest
                    } else {
                        unpacked_path(&manifest)
                    });
                }
            }
        }
        if installed {
            Err(EnginePackageError::incomplete(
                name,
                "package.json could not be resolved",
            ))
        } else {
            Err(EnginePackageError::module_not_found(name))
        }
    })
}

/// Map an ASAR path to its physical unpacked copy.
///
/// The first `.asar` segment is replaced by `.asar.unpacked`; already-unpacked paths stay unchanged.
pub fn unpacked_path(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut start = 0usize;
    while let Some(relative) = path[start..].find(".asar") {
        let index = start + relative;
        let end = index + ".asar".len();
        let boundary = end == bytes.len() || matches!(bytes[end], b'/' | b'\\');
        if boundary {
            return format!("{}.unpacked{}", &path[..end], &path[end..]);
        }
        start = end;
    }
    path.to_owned()
}

#[cfg(test)]
mod tests {
    use super::{KitModuleResolution, unpacked_path};

    #[test]
    fn asar_rewrite_is_segment_aware() {
        assert_eq!(
            unpacked_path("/a/app.asar/pkg/package.json"),
            "/a/app.asar.unpacked/pkg/package.json"
        );
        assert_eq!(
            unpacked_path("/a/app.asar.unpacked/pkg/package.json"),
            "/a/app.asar.unpacked/pkg/package.json"
        );
        assert_eq!(unpacked_path("C:\\app.asar\\x"), "C:\\app.asar.unpacked\\x");
        assert_eq!(unpacked_path("/a/x.asar2/pkg"), "/a/x.asar2/pkg");
    }

    #[test]
    fn lookup_failures_are_missing_kit() {
        let resolved = super::resolve_kit_module(Box::new(|| Err("no kit".to_owned())));
        assert!(matches!(resolved, KitModuleResolution::Missing { .. }));
    }

    #[test]
    fn package_resolution_distinguishes_absent_incomplete_and_invalid_manifests() {
        let root = std::env::temp_dir().join(format!(
            "office-kit-locate-test-{}",
            dsh_prelude::uuid::Uuid::new_v4()
        ));
        let kit = root.join("node_modules/@deepseek-ai/libreoffice-kit/lib/index.js");
        std::fs::create_dir_all(kit.parent().unwrap()).unwrap();
        std::fs::write(&kit, "").unwrap();
        let resolver = super::create_engine_package_resolver(kit.to_string_lossy().into_owned());
        let missing = resolver("@example/absent").unwrap_err();
        assert_eq!(missing.code.as_deref(), Some("MODULE_NOT_FOUND"));

        let incomplete = root.join("node_modules/@example/incomplete");
        std::fs::create_dir_all(&incomplete).unwrap();
        let error = resolver("@example/incomplete").unwrap_err();
        assert!(error.message.contains("incomplete"));

        let invalid = root.join("node_modules/@example/invalid");
        std::fs::create_dir_all(&invalid).unwrap();
        std::fs::write(invalid.join("package.json"), "{invalid").unwrap();
        let error = resolver("@example/invalid").unwrap_err();
        assert_eq!(error.code.as_deref(), Some("ERR_INVALID_PACKAGE_CONFIG"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
