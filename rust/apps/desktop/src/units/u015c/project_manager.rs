//! Desktop profile initialization and native recovery.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use dsh_prelude::serde_json::{Value, json};

use super::core_package_set::{
    DESKTOP_HOST_PACKAGE, desktop_core_package_overrides, verify_desktop_core_package_set,
};

const PROJECT_NAME: &str = "@deepseek-ai/dsh-desktop-runtime";
const DSH_PACKAGE: &str = "@deepseek-ai/dsh";
const CORE_BUILD_PACKAGE: &str = "@deepseek-ai/dsh-subprocess-local";
const WORKSPACE_SETTINGS: &str = "nodeLinker: hoisted\nautoInstallPeers: false\n";
pub const WEB_PROFILE_BUNDLES: [&str; 2] = ["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-web-app"];
pub const PROFILE_PATCH_FILENAME: &str = "cordis.patch.yml";
const PROFILE_PATCH_TEMPLATE: &str = "# Your patch layer for this dsh profile, applied after every bundle layer:\n# a top-level YAML array of loader patch entries (id-targeted config\n# overrides, disables, and insert lists; `!!js` expressions allowed).\n[]\n";
const PROFILE_PNPM_WORKSPACE: &str =
    "packages:\n  - .\n\nnodeLinker: hoisted\nautoInstallPeers: false\n";
const LINK_PROJECTION_DIR: &str = ".dsh-module-fallback";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopPaths {
    pub profile: PathBuf,
    pub lock: PathBuf,
}

pub fn resolve_desktop_paths(dsh_home: impl AsRef<Path>) -> DesktopPaths {
    let profile = dsh_home.as_ref().join("profiles").join("desktop");
    DesktopPaths {
        profile: profile.clone(),
        lock: profile.join("lock"),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopRelease {
    pub schema_version: u8,
    pub version: String,
    pub host_protocol_version: u32,
    pub node_version: String,
    pub pnpm_version: String,
}

fn write_json(path: &Path, value: &Value) -> std::io::Result<()> {
    let body = format!(
        "{}\n",
        dsh_prelude::serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".to_string())
    );
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(body.as_bytes())
}

fn quote_yaml_double(value: &str) -> String {
    dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn workspace_file(overrides: &std::collections::BTreeMap<String, String>) -> String {
    let entries: Vec<_> = overrides.iter().collect();
    if entries.is_empty() {
        return format!("packages:\n  - .\n\n{WORKSPACE_SETTINGS}");
    }
    let override_section = entries
        .iter()
        .map(|(name, spec)| format!("  {}: {}", quote_yaml_double(name), quote_yaml_double(spec)))
        .collect::<Vec<_>>()
        .join("\n");
    let core_build_key = match overrides.get(CORE_BUILD_PACKAGE) {
        Some(spec) => format!("{CORE_BUILD_PACKAGE}@{}", spec.replace("file:./", "file:")),
        None => CORE_BUILD_PACKAGE.to_string(),
    };
    format!(
        "packages:\n  - .\n\noverrides:\n{override_section}\n{WORKSPACE_SETTINGS}allowBuilds:\n  node-pty: true\n  koffi: true\n  fs-ext: true\n  {}: true\n  '@google/genai': false\n  protobufjs: false\n  node-addon-require-builtin: false\n",
        quote_yaml_double(&core_build_key)
    )
}

fn migrate_profile_settings(project_dir: &Path) -> std::io::Result<()> {
    let path = project_dir.join("pnpm-workspace.yaml");
    if !path.exists() {
        return Ok(());
    }
    let legacy = format!(
        "packages:\n  - .\n\n{WORKSPACE_SETTINGS}strictDepBuilds: true\nallowBuilds:\n  node-pty: true\n  koffi: true\n  fs-ext: true\n  \"{CORE_BUILD_PACKAGE}\": true\n  '@google/genai': false\n  protobufjs: false\n  node-addon-require-builtin: false\n"
    );
    if fs::read_to_string(&path)?.replace("\r\n", "\n") == legacy {
        fs::write(&path, workspace_file(&Default::default()))?;
    }
    Ok(())
}

/// Initialize a profile directory; existing files are never touched.
pub fn create_plugin_profile(project_dir: impl AsRef<Path>) -> std::io::Result<()> {
    let dir = project_dir.as_ref();
    fs::create_dir_all(dir)?;
    let manifest_path = dir.join("package.json");
    if !manifest_path.exists() {
        let name = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "profile".to_string());
        write_json(
            &manifest_path,
            &json!({
                "name": format!("dsh-profile-{name}"),
                "private": true,
                "dependencies": {},
                "dsh": {"profile": {"bundles": WEB_PROFILE_BUNDLES}},
            }),
        )?;
    }
    let patch_path = dir.join(PROFILE_PATCH_FILENAME);
    if !patch_path.exists() {
        fs::write(patch_path, PROFILE_PATCH_TEMPLATE)?;
    }
    let workspace_path = dir.join("pnpm-workspace.yaml");
    if !workspace_path.exists() {
        fs::write(workspace_path, PROFILE_PNPM_WORKSPACE)?;
    }
    Ok(())
}

fn points_into(link: &Path, owned_modules: &Path) -> bool {
    fs::read_link(link)
        .ok()
        .map(|target| {
            let resolved = if target.is_absolute() {
                target
            } else {
                link.parent().unwrap_or_else(|| Path::new("")).join(target)
            };
            resolved.starts_with(owned_modules)
        })
        .unwrap_or(false)
}

fn symlinks_under(modules: &Path) -> Vec<PathBuf> {
    let mut links = Vec::new();
    let Ok(entries) = fs::read_dir(modules) else {
        return links;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            links.push(path);
        } else if entry.file_name().to_string_lossy().starts_with('@') && file_type.is_dir() {
            if let Ok(children) = fs::read_dir(&path) {
                for child in children.flatten() {
                    if child.file_type().is_ok_and(|kind| kind.is_symlink()) {
                        links.push(child.path());
                    }
                }
            }
        }
    }
    links
}

/// Remove only package projections left by the retired link backend.
pub fn remove_link_projections(dir: impl AsRef<Path>) -> std::io::Result<()> {
    let dir = dir.as_ref();
    let owned = dir.join(LINK_PROJECTION_DIR);
    if !owned.exists() {
        return Ok(());
    }
    let owned_modules = owned.join("node_modules");
    for link in symlinks_under(&dir.join("node_modules")) {
        if points_into(&link, &owned_modules) {
            fs::remove_file(link)?;
        }
    }
    if owned.exists() {
        fs::remove_dir_all(owned)?;
    }
    Ok(())
}

/// Back up the profile patch and retain only recovery bundles without parsing patch files.
pub fn sanitize_profile(
    profile_dir: impl AsRef<Path>,
    bundles: &[&str],
) -> Result<Option<PathBuf>, String> {
    let profile_dir = profile_dir.as_ref();
    let manifest_path = profile_dir.join("package.json");
    let manifest = if manifest_path.exists() {
        let raw = fs::read_to_string(&manifest_path).map_err(|error| error.to_string())?;
        Some(
            dsh_prelude::serde_json::from_str::<Value>(&raw)
                .map_err(|error| format!("dsh: invalid profile manifest: {error}"))?,
        )
    } else {
        None
    };
    let patch_path = profile_dir.join(PROFILE_PATCH_FILENAME);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis());
    let backup_base = format!("{}.bak-{millis}", patch_path.to_string_lossy());
    let mut backup_path = PathBuf::from(&backup_base);
    let mut ordinal = 0usize;
    while backup_path.exists() {
        ordinal += 1;
        backup_path = PathBuf::from(format!("{backup_base}-{ordinal}"));
    }
    let backup = match fs::rename(&patch_path, &backup_path) {
        Ok(()) => Some(backup_path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.to_string()),
    };
    if let Some(mut manifest) = manifest {
        if !manifest.is_object() {
            return Err("dsh: invalid profile manifest".to_string());
        }
        let root = manifest.as_object_mut().unwrap();
        let dsh = root.entry("dsh".to_string()).or_insert_with(|| json!({}));
        if !dsh.is_object() {
            *dsh = json!({});
        }
        let profile = dsh
            .as_object_mut()
            .unwrap()
            .entry("profile".to_string())
            .or_insert_with(|| json!({}));
        if !profile.is_object() {
            *profile = json!({});
        }
        profile
            .as_object_mut()
            .unwrap()
            .insert("bundles".to_string(), json!(bundles));
        write_json(&manifest_path, &manifest).map_err(|error| error.to_string())?;
    }
    Ok(backup)
}

fn process_exists(pid: u32) -> bool {
    #[cfg(unix)]
    {
        if let Some(pid) = rustix::process::Pid::from_raw(pid as i32) {
            return rustix::process::test_kill_process(pid).is_ok();
        }
        return false;
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

/// Initializes the Desktop profile and disables third-party bundles during recovery.
pub struct DesktopProjectManager {
    pub paths: DesktopPaths,
    pub runtime_dsh: PathBuf,
}

impl DesktopProjectManager {
    pub fn new(paths: DesktopPaths, runtime_dsh: impl AsRef<Path>) -> Self {
        Self {
            paths,
            runtime_dsh: runtime_dsh.as_ref().to_path_buf(),
        }
    }

    /// Back up the profile patch and disable third-party bundles without loading resources.
    pub async fn disable_all_plugins(&self) -> Result<Option<PathBuf>, String> {
        self.with_lock(|| sanitize_profile(&self.paths.profile, &WEB_PROFILE_BUNDLES))
    }

    /// Validate application metadata and prepare the external plugin profile without installing packages.
    pub async fn apply_release(&self) -> Result<(), String> {
        self.with_lock(|| {
            validate_runtime_descriptor_basic(&self.runtime_dsh)?;
            migrate_profile_settings(&self.paths.profile).map_err(|error| error.to_string())?;
            create_plugin_profile(&self.paths.profile).map_err(|error| error.to_string())?;
            remove_link_projections(&self.paths.profile).map_err(|error| error.to_string())?;
            Ok(())
        })
    }

    /// Cross-lane runtime validation facade. The full `runtime-tree` owner must replace this
    /// basic descriptor parse with its signed inventory verification during integration.
    fn with_lock<T>(&self, operation: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        fs::create_dir_all(&self.paths.profile).map_err(|error| error.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.paths.profile, fs::Permissions::from_mode(0o700));
        }
        let real_profile =
            fs::canonicalize(&self.paths.profile).map_err(|error| error.to_string())?;
        let lock_path = real_profile.join("lock");
        let create = || {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options.open(&lock_path)
        };
        let mut descriptor = match create() {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let metadata =
                    fs::symlink_metadata(&lock_path).map_err(|error| error.to_string())?;
                if metadata.file_type().is_symlink() || !metadata.is_file() {
                    return Err("desktop project: profile lock is not a regular file".to_string());
                }
                let mut raw = String::new();
                fs::File::open(&lock_path)
                    .and_then(|mut file| file.read_to_string(&mut raw))
                    .map_err(|error| error.to_string())?;
                let owner = raw.trim().parse::<u32>().ok();
                let active = match owner {
                    Some(pid) if pid > 0 => process_exists(pid),
                    _ => true,
                };
                if active {
                    return Err("desktop project: another profile operation is active".to_string());
                }
                fs::remove_file(&lock_path).map_err(|error| error.to_string())?;
                create().map_err(|error| error.to_string())?
            }
            Err(error) => return Err(error.to_string()),
        };
        let result = (|| {
            writeln!(descriptor, "{}", std::process::id()).map_err(|error| error.to_string())?;
            descriptor.sync_all().map_err(|error| error.to_string())?;
            operation()
        })();
        drop(descriptor);
        let _ = fs::remove_file(&lock_path);
        result
    }
}

/// Runtime validation facade currently local to the project manager. It catches absent/corrupt
/// descriptors before any profile mutation; integrity inventory is owned by the runtime-tree lane.
pub fn validate_runtime_descriptor_basic(runtime_dsh: &Path) -> Result<(), String> {
    let path = runtime_dsh.join("desktop-runtime.json");
    let raw = fs::read_to_string(&path).map_err(|error| {
        format!(
            "desktop runtime: failed to read {}: {error}",
            path.display()
        )
    })?;
    dsh_prelude::serde_json::from_str::<Value>(&raw)
        .map_err(|error| format!("desktop runtime: invalid descriptor: {error}"))?;
    Ok(())
}

/// Create build-only project metadata for materializing the signed runtime.
pub fn create_runtime_project_metadata(
    project_dir: impl AsRef<Path>,
    release: &DesktopRelease,
) -> Result<(), String> {
    let project_dir = project_dir.as_ref();
    fs::create_dir_all(project_dir).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(project_dir, fs::Permissions::from_mode(0o700));
    }
    let package_set = verify_desktop_core_package_set(project_dir, &release.version)?;
    let overrides = desktop_core_package_overrides(&package_set);
    let manifest = json!({
        "name": PROJECT_NAME,
        "private": true,
        "version": "0.0.0",
        "dependencies": overrides.iter().map(|(k,v)|(k.clone(),v.clone())).collect::<std::collections::BTreeMap<_,_>>(),
        "dsh": {"profile": {"bundles": WEB_PROFILE_BUNDLES}},
    });
    write_json(&project_dir.join("package.json"), &manifest).map_err(|error| error.to_string())?;
    fs::write(
        project_dir.join("pnpm-workspace.yaml"),
        workspace_file(&overrides),
    )
    .map_err(|error| error.to_string())
}

/// Create metadata for the unpackaged development project that links the current workspace.
pub fn create_development_project_metadata(
    project_dir: impl AsRef<Path>,
    release: &DesktopRelease,
) -> Result<(), String> {
    let project_dir = project_dir.as_ref();
    fs::create_dir_all(project_dir).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(project_dir, fs::Permissions::from_mode(0o700));
    }
    let manifest = json!({
        "name": PROJECT_NAME,
        "private": true,
        "version": "0.0.0",
        "dependencies": {
            DSH_PACKAGE: release.version,
            DESKTOP_HOST_PACKAGE: release.version,
        },
        "dsh": {"profile": {"bundles": WEB_PROFILE_BUNDLES}},
    });
    write_json(&project_dir.join("package.json"), &manifest).map_err(|error| error.to_string())?;
    fs::write(
        project_dir.join("pnpm-workspace.yaml"),
        workspace_file(&Default::default()),
    )
    .map_err(|error| error.to_string())
}

/// Expose exact workspace generation for packaging metadata tests.
pub fn desktop_workspace_file(overrides: &std::collections::BTreeMap<String, String>) -> String {
    workspace_file(overrides)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_defaults_match_oracle() {
        assert_eq!(
            desktop_workspace_file(&Default::default()),
            "packages:\n  - .\n\nnodeLinker: hoisted\nautoInstallPeers: false\n"
        );
    }

    #[test]
    fn workspace_overrides_are_sorted_and_allow_core_build() {
        let overrides: std::collections::BTreeMap<_, _> = [
            ("z".to_string(), "file:./z.tgz".to_string()),
            (
                CORE_BUILD_PACKAGE.to_string(),
                "file:./desktop-packages/core.tgz".to_string(),
            ),
        ]
        .into_iter()
        .collect();
        let text = desktop_workspace_file(&overrides);
        assert!(text.contains("overrides:\n  \"@deepseek-ai/dsh-subprocess-local\": \"file:./desktop-packages/core.tgz\"\n  \"z\": \"file:./z.tgz\"\n"));
        assert!(text.contains(
            "  \"@deepseek-ai/dsh-subprocess-local@file:desktop-packages/core.tgz\": true"
        ));
    }

    #[test]
    fn profile_initialization_preserves_unknown_files() {
        let root = std::env::temp_dir().join(format!("dsh-project-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("user-file"), "retain").unwrap();
        create_plugin_profile(&root).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("user-file")).unwrap(),
            "retain"
        );
        assert_eq!(
            fs::read_to_string(root.join("pnpm-workspace.yaml")).unwrap(),
            PROFILE_PNPM_WORKSPACE
        );
        assert!(
            fs::read_to_string(root.join(PROFILE_PATCH_FILENAME))
                .unwrap()
                .contains("[]")
        );
        create_plugin_profile(&root).unwrap();
        let _ = fs::remove_dir_all(&root);
    }
}
