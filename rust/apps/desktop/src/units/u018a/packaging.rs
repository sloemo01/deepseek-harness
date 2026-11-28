//! Native implementations of the deterministic Desktop packaging helpers.
//!
//! Operations that inherently belong to signing infrastructure are expressed against
//! narrow traits, while validation, paths, file contents, argument construction, and
//! orchestration order remain in this unit.

use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};

use dsh_prelude::{
    anyhow::{Result, anyhow, bail, ensure},
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
};

fn lowercase_hex_24(value: &str) -> bool {
    value.len() == 24
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// Embedded qualification identity and version pair.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstalledUpdateRunIdentity {
    pub id: String,
    pub versions: [String; 2],
}

/// Installed package metadata needed before the production main entry loads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstalledUpdatePackageMetadata {
    pub version: Option<String>,
    pub dsh_desktop_app_id: Option<String>,
}

/// Shared paths for both qualification versions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstalledUpdateIdentityPaths {
    pub root: PathBuf,
    pub user_data: PathBuf,
    pub harness_home: PathBuf,
    pub journals: PathBuf,
}

/// Minimal application path API used before readiness.
pub trait DesktopApplicationPaths {
    fn get_path(&self, name: &str) -> PathBuf;
    fn set_path(&mut self, name: &str, path: &Path);
}

/// Keep test application data and journals outside the replaceable installation tree.
pub fn configure_installed_update_identity(
    app: &mut dyn DesktopApplicationPaths,
    run: &InstalledUpdateRunIdentity,
    metadata: &InstalledUpdatePackageMetadata,
    environment: &mut HashMap<String, String>,
) -> Result<InstalledUpdateIdentityPaths> {
    ensure!(
        lowercase_hex_24(&run.id)
            && metadata.dsh_desktop_app_id.as_deref()
                == Some(format!("com.deepseek.dsh.qualification.q{}", run.id).as_str())
            && metadata
                .version
                .as_ref()
                .is_some_and(|version| run.versions.contains(version)),
        "installed update: qualification package identity does not match its bootstrap"
    );
    let root = app
        .get_path("appData")
        .join("dsh-update-qualification")
        .join(&run.id);
    let paths = InstalledUpdateIdentityPaths {
        user_data: root.join("user-data"),
        harness_home: root.join("dsh-home"),
        journals: root.join("journals"),
        root,
    };
    for directory in [&paths.user_data, &paths.harness_home, &paths.journals] {
        fs::create_dir_all(directory)?;
    }
    app.set_path("userData", &paths.user_data);
    app.set_path("sessionData", &paths.user_data);
    environment.insert(
        "DSH_HOME".into(),
        paths.harness_home.to_string_lossy().into_owned(),
    );
    environment.insert(
        "DSH_DESKTOP_UPDATE_JOURNAL_DIR".into(),
        paths.journals.to_string_lossy().into_owned(),
    );
    Ok(paths)
}

/// Validated Windows packaging worker limits and archive compression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowsPackageSettings {
    pub signature_cache_concurrency: u8,
    pub pack_concurrency: u64,
    pub compression_level: u8,
}

/// Validate worker limits and compression without accessing signing hardware.
/// File-owned compression takes precedence over the electron-builder environment override.
pub fn resolve_windows_package_settings(
    environment: &HashMap<String, String>,
) -> Result<WindowsPackageSettings> {
    let signature = environment
        .get("DSH_DESKTOP_WINDOWS_SIGNATURE_CACHE_CONCURRENCY")
        .map_or("4", String::as_str);
    ensure!(
        signature.len() == 1 && matches!(signature.as_bytes()[0], b'1'..=b'8'),
        "desktop package: DSH_DESKTOP_WINDOWS_SIGNATURE_CACHE_CONCURRENCY must be an integer from 1 to 8"
    );
    let pack = environment
        .get("DSH_DESKTOP_WINDOWS_PACK_CONCURRENCY")
        .map_or("4", String::as_str);
    let pack_value = if pack.bytes().all(|byte| byte.is_ascii_digit())
        && !pack.starts_with('0')
        && !pack.is_empty()
    {
        pack.parse::<u64>()
            .ok()
            .filter(|value| *value <= 9_007_199_254_740_991)
    } else {
        None
    };
    ensure!(
        pack_value.is_some(),
        "desktop package: DSH_DESKTOP_WINDOWS_PACK_CONCURRENCY must be a positive integer"
    );
    let compression = environment
        .get("DSH_DESKTOP_WINDOWS_COMPRESSION_LEVEL")
        .or_else(|| environment.get("ELECTRON_BUILDER_COMPRESSION_LEVEL"))
        .map_or("3", String::as_str);
    ensure!(
        compression.len() == 1
            && compression
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_digit()),
        "desktop package: DSH_DESKTOP_WINDOWS_COMPRESSION_LEVEL must be an integer from 0 to 9"
    );
    Ok(WindowsPackageSettings {
        signature_cache_concurrency: signature.parse().expect("validated digit"),
        pack_concurrency: pack_value.expect("validated positive integer"),
        compression_level: compression.parse().expect("validated digit"),
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopPackagePlatform {
    Darwin,
    Win32,
}

/// Copy the platform launcher into the application's public command directory.
pub fn prepare_desktop_cli(
    destination: impl AsRef<Path>,
    platform: DesktopPackagePlatform,
    cli_source_directory: impl AsRef<Path>,
) -> io::Result<PathBuf> {
    let name = match platform {
        DesktopPackagePlatform::Win32 => "dsh.cmd",
        DesktopPackagePlatform::Darwin => "dsh",
    };
    let bin = destination.as_ref().join("bin");
    fs::create_dir_all(&bin)?;
    let command = bin.join(name);
    fs::copy(cli_source_directory.as_ref().join(name), &command)?;
    #[cfg(unix)]
    if platform == DesktopPackagePlatform::Darwin {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&command, fs::Permissions::from_mode(0o755))?;
    }
    Ok(command)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopArchitecture {
    Arm64,
    X64,
}

fn valid_macos_minimum_version(value: &str) -> bool {
    let mut parts = value.split('.');
    let valid = matches!(parts.next(), Some(major) if !major.is_empty() && major.bytes().all(|byte| byte.is_ascii_digit()))
        && matches!(parts.next(), Some(minor) if !minor.is_empty() && minor.bytes().all(|byte| byte.is_ascii_digit()))
        && matches!(parts.next(), None | Some("") | Some(_));
    if !valid {
        return false;
    }
    let count = value.split('.').count();
    (2..=3).contains(&count)
        && value
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Arguments passed to clang for the command-link helper.
pub fn command_link_clang_arguments(
    arch: DesktopArchitecture,
    minimum_version: &str,
    source: &Path,
    output: &Path,
) -> Vec<String> {
    vec![
        "-std=c11".into(),
        "-O2".into(),
        "-Wall".into(),
        "-Wextra".into(),
        "-Werror".into(),
        "-arch".into(),
        match arch {
            DesktopArchitecture::Arm64 => "arm64".into(),
            DesktopArchitecture::X64 => "x86_64".into(),
        },
        format!("-mmacosx-version-min={minimum_version}"),
        source.to_string_lossy().into_owned(),
        "-o".into(),
        output.to_string_lossy().into_owned(),
    ]
}

/// Compile the command-link helper before signing Desktop resources.
pub fn prepare_command_link(
    destination: impl AsRef<Path>,
    arch: DesktopArchitecture,
    minimum_version: &str,
    cli_source_directory: impl AsRef<Path>,
) -> Result<PathBuf> {
    ensure!(
        cfg!(target_os = "macos") && valid_macos_minimum_version(minimum_version),
        "desktop command link: a macOS host and Electron minimum version are required"
    );
    fs::create_dir_all(destination.as_ref())?;
    let output = destination.as_ref().join("link-entry");
    let arguments = command_link_clang_arguments(
        arch,
        minimum_version,
        &cli_source_directory.as_ref().join("link-entry.c"),
        &output,
    );
    let status = Command::new("clang").args(arguments).status()?;
    ensure!(status.success(), "desktop command link: clang failed");
    Ok(output)
}

/// Minimal validated manifest fields used by bootstrap preparation.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct InstalledUpdateRunManifest {
    pub schema_version: u32,
    pub id: String,
    pub root: PathBuf,
    pub versions: [String; 2],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum PrereleaseIdentifier {
    Numeric(u64),
    Text,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SemanticVersion {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<(PrereleaseIdentifier, String)>,
}

fn numeric_component(value: &str) -> Option<u64> {
    if value.is_empty()
        || !value.bytes().all(|byte| byte.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0'))
    {
        return None;
    }
    value.parse().ok()
}

fn parse_semantic_version(value: &str) -> Option<SemanticVersion> {
    if value.contains('+') {
        return None;
    }
    let (release, prerelease) = value
        .split_once('-')
        .map_or((value, None), |(release, pre)| (release, Some(pre)));
    let release_parts: Vec<&str> = release.split('.').collect();
    if release_parts.len() != 3 {
        return None;
    }
    let major = numeric_component(release_parts[0])?;
    let minor = numeric_component(release_parts[1])?;
    let patch = numeric_component(release_parts[2])?;
    let prerelease = match prerelease {
        None => Vec::new(),
        Some(raw) => {
            let mut identifiers = Vec::new();
            for identifier in raw.split('.') {
                if identifier.is_empty()
                    || !identifier
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                {
                    return None;
                }
                let kind = if identifier.bytes().all(|byte| byte.is_ascii_digit()) {
                    if identifier.len() > 1 && identifier.starts_with('0') {
                        return None;
                    }
                    PrereleaseIdentifier::Numeric(identifier.parse().ok()?)
                } else {
                    PrereleaseIdentifier::Text
                };
                identifiers.push((kind, identifier.to_owned()));
            }
            identifiers
        }
    };
    Some(SemanticVersion {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn compare_semantic_versions(
    left: &SemanticVersion,
    right: &SemanticVersion,
) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    (left.major, left.minor, left.patch)
        .cmp(&(right.major, right.minor, right.patch))
        .then_with(
            || match (left.prerelease.is_empty(), right.prerelease.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (l, r) in left.prerelease.iter().zip(&right.prerelease) {
                        let ordering = match (l.0, r.0) {
                            (
                                PrereleaseIdentifier::Numeric(a),
                                PrereleaseIdentifier::Numeric(b),
                            ) => a.cmp(&b),
                            (PrereleaseIdentifier::Numeric(_), PrereleaseIdentifier::Text) => {
                                Ordering::Less
                            }
                            (PrereleaseIdentifier::Text, PrereleaseIdentifier::Numeric(_)) => {
                                Ordering::Greater
                            }
                            (PrereleaseIdentifier::Text, PrereleaseIdentifier::Text) => {
                                l.1.cmp(&r.1)
                            }
                        };
                        if ordering != Ordering::Equal {
                            return ordering;
                        }
                    }
                    left.prerelease.len().cmp(&right.prerelease.len())
                }
            },
        )
}

fn qualification_version_pattern(version: &str) -> bool {
    let Some((release, prerelease)) = version.split_once('-') else {
        return false;
    };
    if release.split('.').count() != 3
        || !release
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return false;
    }
    if let Some(rest) = prerelease.strip_prefix("nightly.") {
        return !rest.is_empty()
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.');
    }
    let parts: Vec<&str> = prerelease.split('.').collect();
    if parts.len() < 3 {
        return false;
    }
    let last = parts[parts.len() - 1];
    let date = parts[parts.len() - 2];
    date.len() == 8
        && date.bytes().all(|byte| byte.is_ascii_digit())
        && !last.is_empty()
        && last.bytes().all(|byte| byte.is_ascii_digit())
        && !last.starts_with('0')
        && parts[..parts.len() - 2].iter().all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn validate_qualification_versions(versions: &[String; 2]) -> Result<()> {
    let parsed = versions
        .iter()
        .map(|version| {
            if qualification_version_pattern(version) {
                parse_semantic_version(version)
            } else {
                None
            }
        })
        .collect::<Option<Vec<_>>>();
    ensure!(
        parsed.is_some_and(|parsed| compare_semantic_versions(&parsed[0], &parsed[1]).is_lt()),
        "installed update: two increasing dated test versions are required"
    );
    Ok(())
}

fn loose_semver_valid(version: &str) -> bool {
    parse_semantic_version(version).is_some()
        || version
            .strip_prefix('v')
            .and_then(parse_semantic_version)
            .is_some()
}

fn normalize_resolved_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut output = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            other => output.push(other.as_os_str()),
        }
    }
    output
}

fn validate_run_manifest(
    value: &Value,
    manifest_path: &Path,
) -> Result<InstalledUpdateRunManifest> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("installed update: invalid run manifest"))?;
    let invalid = || anyhow!("installed update: invalid run manifest");
    let changed = || {
        anyhow!(
            "installed update: manifest identity, location, versions, or test destination changed"
        )
    };
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    let versions = object
        .get("versions")
        .and_then(Value::as_array)
        .filter(|versions| versions.len() == 2)
        .and_then(|versions| {
            Some([
                versions[0].as_str()?.to_owned(),
                versions[1].as_str()?.to_owned(),
            ])
        })
        .ok_or_else(changed)?;
    validate_qualification_versions(&versions).map_err(|_| changed())?;
    let root = object
        .get("root")
        .and_then(Value::as_str)
        .ok_or_else(changed)?;
    let parent = normalize_resolved_path(
        manifest_path
            .parent()
            .ok_or_else(|| anyhow!("installed update: invalid run manifest"))?,
    );
    ensure!(
        object.get("schemaVersion").and_then(Value::as_u64) == Some(1) && lowercase_hex_24(id),
        "installed update: invalid run manifest"
    );
    ensure!(
        normalize_resolved_path(Path::new(root)) == parent
            && object.get("environment").and_then(Value::as_str) == Some("test")
            && object.get("origin").and_then(Value::as_str)
                == Some("https://download-test.deepseek.com")
            && object.get("bucket").and_then(Value::as_str)
                == Some("bj-toc-download-test-1320056602")
            && object.get("appId").and_then(Value::as_str)
                == Some(format!("com.deepseek.dsh.qualification.q{id}").as_str())
            && object.get("productName").and_then(Value::as_str)
                == Some(format!("DSH Update Test {id}").as_str())
            && object.get("feedKey").and_then(Value::as_str)
                == Some(format!("dsh-desk/feeds/qualification/{id}/win-x64/nightly.yml").as_str())
            && object.get("binPrefix").and_then(Value::as_str)
                == Some(format!("dsh-desk/bin/qualification/{id}/win-x64").as_str()),
        "installed update: manifest identity, location, versions, or test destination changed"
    );
    let source = object
        .get("source")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("installed update: missing source version and commit"))?;
    let source_version = source.get("version").and_then(Value::as_str);
    let commit = source.get("commit").and_then(Value::as_str);
    let dirty_files = source.get("dirtyFiles").and_then(Value::as_array);
    let created_at = object.get("createdAt").and_then(Value::as_str);
    ensure!(
        source_version.is_some_and(loose_semver_valid)
            && commit.is_some_and(|commit| (40..=64).contains(&commit.len())
                && commit
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
            && dirty_files.is_some_and(|files| files.iter().all(Value::is_string))
            && created_at
                .is_some_and(
                    |time| dsh_prelude::chrono::DateTime::parse_from_rfc3339(time).is_ok()
                ),
        "installed update: invalid source version, commit, file list, or creation time"
    );
    Ok(InstalledUpdateRunManifest {
        schema_version: 1,
        id: id.to_owned(),
        root: parent,
        versions,
    })
}

async fn copy_file_exclusive(source: &Path, destination: &Path) -> io::Result<()> {
    let buffer = dsh_prelude::tokio::fs::read(source).await?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    output.write_all(&buffer)?;
    output.sync_all()
}

/// Write the shared qualification entry for both versions; refuse to overwrite an existing preparation.
pub async fn prepare_installed_update_bootstrap(
    manifest: impl AsRef<Path>,
    identity_source: impl AsRef<Path>,
) -> Result<PathBuf> {
    let raw = dsh_prelude::tokio::fs::read_to_string(manifest.as_ref()).await?;
    let value: Value = dsh_prelude::serde_json::from_str(&raw)?;
    let run = validate_run_manifest(&value, manifest.as_ref())?;
    let directory = run.root.join("bootstrap");
    dsh_prelude::tokio::fs::create_dir(&directory).await?;
    copy_file_exclusive(
        identity_source.as_ref(),
        &directory.join("installed-update-identity.mjs"),
    )
    .await?;
    let compact = json!({ "id": run.id, "versions": run.versions }).to_string();
    let entry = format!(
        "import {{ app }} from 'electron'\nimport {{ readFileSync }} from 'node:fs'\nimport {{ join }} from 'node:path'\nimport {{ configureInstalledUpdateIdentity }} from './installed-update-identity.mjs'\n\nconst run = {compact}\nconst metadata = JSON.parse(readFileSync(join(app.getAppPath(), 'package.json'), 'utf8'))\nconfigureInstalledUpdateIdentity(app, run, metadata, process.env)\nawait import('./lib/main.js')\n"
    );
    let path = directory.join("qualification-bootstrap.mjs");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(entry.as_bytes())?;
    file.sync_all()?;
    Ok(directory)
}

/// Notary submission and disk-image verification seams implemented by signing infrastructure.
#[dsh_prelude::async_trait]
pub trait MacOSNotarizationSubmit {
    async fn submit(&self, options: Value) -> Result<()>;
}

pub trait MacOSDiskImageVerify {
    fn verify(&self, path: &Path, expected: &Value) -> Result<()>;
}

/// Submit one generated DMG to Apple, staple its ticket, and verify Gatekeeper acceptance.
/// Returns false for non-DMG artifacts exactly like the oracle's early return.
pub async fn notarize_macos_disk_image_artifact(
    artifact_file: impl AsRef<Path>,
    credentials: &Value,
    expected: &Value,
    submit: &dyn MacOSNotarizationSubmit,
    verify: &dyn MacOSDiskImageVerify,
) -> Result<bool> {
    let file = artifact_file.as_ref();
    if !file
        .file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with(".dmg"))
    {
        return Ok(false);
    }
    let blockmap = file.with_file_name(format!(
        "{}.blockmap",
        file.file_name()
            .expect("artifact path has a file name")
            .to_string_lossy()
    ));
    match fs::remove_file(&blockmap) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let mut options = credentials
        .as_object()
        .cloned()
        .ok_or_else(|| anyhow!("desktop macOS notarization: credentials must be an object"))?;
    options.insert(
        "appPath".into(),
        Value::String(file.to_string_lossy().into_owned()),
    );
    submit.submit(Value::Object(options)).await?;
    verify.verify(file, expected)?;
    println!(
        "desktop macOS notarization: verified disk image {}",
        file.display()
    );
    Ok(true)
}

/// Secret values that must be masked in measured notarization output. Key matching is
/// case-insensitive and includes the exact oracle's `password|key|appleId` terms.
pub fn notarization_secret_values(options: &HashMap<String, String>) -> Vec<String> {
    options
        .iter()
        .filter(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            lower.contains("password") || lower.contains("key") || lower.contains("appleid")
        })
        .map(|(_, value)| value.clone())
        .collect()
}

/// electron-builder's package-manifest cleanup. The return is `None` when no byte
/// replacement is needed, matching `createTransformer`; pretty output has no trailing newline.
pub fn cleanup_runtime_package_json(
    raw: &str,
    is_main: bool,
    remove_package_scripts: bool,
    remove_package_keywords: bool,
) -> Result<Option<String>> {
    let mut data: Value = match dsh_prelude::serde_json::from_str(raw) {
        Ok(data) => data,
        Err(error) => {
            dsh_prelude::tracing::warn!(error = %error, "desktop runtime manifest: invalid package metadata");
            return Ok(None);
        }
    };
    let Some(object) = data.as_object_mut() else {
        return Ok(None);
    };
    const IGNORED: &[&str] = &[
        "dist",
        "gitHead",
        "build",
        "jspm",
        "ava",
        "xo",
        "nyc",
        "eslintConfig",
        "contributors",
        "bundleDependencies",
        "tags",
    ];
    let remove_babel = object
        .get("dependencies")
        .and_then(Value::as_object)
        .is_some_and(|dependencies| !dependencies.keys().any(|name| name.starts_with("babel")));
    let mut changed = false;
    let names: Vec<String> = object.keys().cloned().collect();
    for name in names {
        if name.starts_with('_')
            || IGNORED.contains(&name.as_str())
            || (remove_package_scripts && name == "scripts")
            || (remove_package_keywords && name == "keywords")
            || (is_main && name == "devDependencies")
            || (!is_main && name == "bugs")
            || (remove_babel && name == "babel")
        {
            object.remove(&name);
            changed = true;
        }
    }
    if changed {
        Ok(Some(dsh_prelude::serde_json::to_string_pretty(&data)?))
    } else {
        Ok(None)
    }
}

/// Default electron-builder-equivalent transform for dependency manifests below
/// `node_modules`; main metadata and unrelated files are left unchanged.
pub fn runtime_package_manifest_transform(path: &Path) -> Result<Option<String>> {
    if path.file_name() != Some(std::ffi::OsStr::new("package.json"))
        || !path
            .components()
            .any(|component| component.as_os_str() == std::ffi::OsStr::new("node_modules"))
    {
        return Ok(None);
    }
    let raw = fs::read_to_string(path)?;
    cleanup_runtime_package_json(&raw, false, true, true)
}

/// Materialize the same dependency manifest bytes electron-builder puts in the archive.
pub async fn prepare_runtime_manifests(root: impl AsRef<Path>) -> Result<()> {
    prepare_runtime_manifests_with(root, |path| runtime_package_manifest_transform(&path)).await
}

/// Materialize dependency manifests through a supplied electron-builder-equivalent transformer.
pub async fn prepare_runtime_manifests_with(
    root: impl AsRef<Path>,
    transform: impl Fn(PathBuf) -> Result<Option<String>>,
) -> Result<()> {
    let modules = root.as_ref().join("node_modules");
    let mut stack = vec![modules];
    while let Some(directory) = stack.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                stack.push(path);
            } else if file_type.is_file()
                && entry.file_name() == "package.json"
                && let Some(transformed) = transform(path.clone())?
            {
                dsh_prelude::tokio::fs::write(path, transformed).await?;
            }
        }
    }
    Ok(())
}

/// Validate the worker argv shape exactly.
pub fn validate_installed_update_worker_arguments<'a>(
    manifest: Option<&'a str>,
    version: Option<&'a str>,
    extra: &[String],
) -> Result<(&'a str, &'a str)> {
    match (manifest, version, extra.is_empty()) {
        (Some(manifest), Some(version), true) if !manifest.is_empty() && !version.is_empty() => {
            Ok((manifest, version))
        }
        _ => bail!("invalid worker arguments"),
    }
}

/// Metadata recorded by the live parent for one version-scoped packaging worker.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct InstalledUpdateWorkerRecord {
    pub mode: String,
    pub id: String,
    pub version: String,
    pub pid: u32,
}

pub fn validate_installed_update_worker_record(
    record: &InstalledUpdateWorkerRecord,
    run_id: &str,
    version: &str,
    parent_pid: u32,
) -> Result<()> {
    ensure!(
        record.mode == "operator-authorized-single-version"
            && record.id == run_id
            && record.version == version
            && record.pid == parent_pid,
        "worker is not owned by the authorized parent"
    );
    Ok(())
}

/// Escape a machine-owned secret for the GitHub Actions log masker.
pub fn github_actions_mask(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// Hand a machine App key to the token action after Environment approval, masking before output.
pub fn read_desktop_app_key(key_file: &Path, github_output: &Path) -> Result<String> {
    let key = fs::read_to_string(key_file).map_err(|_| {
        anyhow!("Desktop publication: cannot hand the configured App key to the token action.")
    })?;
    println!("::add-mask::{}", github_actions_mask(&key));
    let delimiter = dsh_prelude::uuid::Uuid::new_v4().to_string();
    let mut output = OpenOptions::new()
        .create(true)
        .append(true)
        .open(github_output)
        .map_err(|_| {
            anyhow!("Desktop publication: cannot hand the configured App key to the token action.")
        })?;
    writeln!(output, "private-key<<{delimiter}\n{key}\n{delimiter}").map_err(|_| {
        anyhow!("Desktop publication: cannot hand the configured App key to the token action.")
    })?;
    Ok(delimiter)
}

/// Exactly one cache-management operation may be selected.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WindowsSignatureCacheOperation {
    MigrateFrom(PathBuf),
    Usage,
    Clear,
}

pub fn select_windows_signature_cache_operation(
    from: Option<&str>,
    usage: bool,
    clear: bool,
) -> Result<WindowsSignatureCacheOperation> {
    ensure!(
        [from.is_some(), usage, clear]
            .into_iter()
            .filter(|selected| *selected)
            .count()
            == 1,
        "Specify exactly one of --from <old-cache>, --usage or --clear"
    );
    if let Some(from) = from {
        Ok(WindowsSignatureCacheOperation::MigrateFrom(PathBuf::from(
            from,
        )))
    } else if usage {
        Ok(WindowsSignatureCacheOperation::Usage)
    } else {
        Ok(WindowsSignatureCacheOperation::Clear)
    }
}

/// Output keys written by the macOS Actions adapter.
pub fn macos_ci_output(version: &str, skip_notarization: bool) -> String {
    format!(
        "version={version}\nartifacts={}\nmode={}\n",
        if skip_notarization {
            "unnotarized-artifacts"
        } else {
            "artifacts"
        },
        if skip_notarization {
            "unnotarized-debug"
        } else {
            "signed"
        }
    )
}

/// Summary written by the macOS Actions adapter.
pub fn macos_ci_summary(
    arch: &str,
    version: &str,
    commit: &str,
    channel: Option<&str>,
    source_ref: Option<&str>,
    preset: Option<&str>,
    skip_notarization: bool,
) -> String {
    let mut summary = format!(
        "macOS {arch} signed installer\n\nVersion: {version}\n\nCommit: {commit}\n\nChannel: {}\n\nSource: {}\n\nPreset: {}\n",
        channel.unwrap_or(""),
        source_ref.unwrap_or(""),
        preset.unwrap_or("")
    );
    if skip_notarization {
        summary.push_str("\nWARNING: signed but NOT notarized or stapled. Internal debugging only; Gatekeeper may block downloaded copies. Not qualified for distribution or update publishing.\n");
    }
    summary
}

/// Summary written by the Windows Actions adapter.
pub fn windows_ci_summary(
    mode: &str,
    version: &str,
    commit: &str,
    channel: Option<&str>,
    source_ref: Option<&str>,
    preset: Option<&str>,
) -> String {
    format!(
        "Windows x64 {mode} installer\n\nVersion: {version}\n\nCommit: {commit}\n\nChannel: {}\n\nSource: {}\n\nPreset: {}\n",
        channel.unwrap_or(""),
        source_ref.unwrap_or(""),
        preset.unwrap_or("")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_settings_validate_exact_ranges_and_precedence() {
        let mut environment = HashMap::new();
        assert_eq!(
            resolve_windows_package_settings(&environment)
                .unwrap()
                .pack_concurrency,
            4
        );
        environment.insert("ELECTRON_BUILDER_COMPRESSION_LEVEL".into(), "9".into());
        assert_eq!(
            resolve_windows_package_settings(&environment)
                .unwrap()
                .compression_level,
            9
        );
        environment.insert("DSH_DESKTOP_WINDOWS_COMPRESSION_LEVEL".into(), "1".into());
        assert_eq!(
            resolve_windows_package_settings(&environment)
                .unwrap()
                .compression_level,
            1
        );
        environment.insert(
            "DSH_DESKTOP_WINDOWS_SIGNATURE_CACHE_CONCURRENCY".into(),
            "0".into(),
        );
        assert!(resolve_windows_package_settings(&environment).is_err());
    }

    #[test]
    fn actions_masking_escapes_percent_before_newlines() {
        assert_eq!(github_actions_mask("a%\r\nb"), "a%25%0D%0Ab");
    }

    #[test]
    fn run_manifest_validation_accepts_generated_shape_and_rejects_alterations() {
        let root = std::env::temp_dir().join(format!(
            "dsh-u018a-manifest-{}-{}",
            std::process::id(),
            dsh_prelude::chrono::Utc::now()
                .timestamp_nanos_opt()
                .unwrap_or_default()
        ));
        fs::create_dir_all(&root).unwrap();
        let id = "a".repeat(24);
        let manifest = json!({
            "schemaVersion": 1,
            "id": id,
            "root": root,
            "createdAt": "2026-09-14T00:00:00.000Z",
            "source": {"version":"0.1.5-rc.2","commit":"a".repeat(40),"dirtyFiles":[]},
            "versions": ["0.1.6-nightly.20260914.1", "0.1.6-nightly.20260914.2"],
            "appId": format!("com.deepseek.dsh.qualification.q{}", "a".repeat(24)),
            "productName": format!("DSH Update Test {}", "a".repeat(24)),
            "environment": "test",
            "origin": "https://download-test.deepseek.com",
            "bucket": "bj-toc-download-test-1320056602",
            "feedKey": format!("dsh-desk/feeds/qualification/{}/win-x64/nightly.yml", "a".repeat(24)),
            "binPrefix": format!("dsh-desk/bin/qualification/{}/win-x64", "a".repeat(24)),
        });
        let path = root.join("run.json");
        assert!(validate_run_manifest(&manifest, &path).is_ok());
        for field in ["origin", "bucket", "appId", "root", "feedKey", "binPrefix"] {
            let mut changed = manifest.clone();
            changed[field] = Value::String("unexpected".into());
            assert!(validate_run_manifest(&changed, &path).is_err(), "{field}");
        }
        let mut changed = manifest.clone();
        changed["versions"] = json!(["0.1.6-nightly.20260914.2", "0.1.6-nightly.20260914.1"]);
        assert!(validate_run_manifest(&changed, &path).is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn runtime_manifest_cleanup_matches_electron_builder_bytes() {
        let raw = r#"{"name":"nested","version":"1.0.0","scripts":{"test":"vitest"},"keywords":["example"],"bugs":"https://example.com","main":"index.js","dependencies":{"runtime":"1.0.0"},"_where":"x","dist":{}}"#;
        let cleaned = cleanup_runtime_package_json(raw, false, true, true)
            .unwrap()
            .unwrap();
        let value: Value = dsh_prelude::serde_json::from_str(&cleaned).unwrap();
        assert_eq!(
            value,
            json!({"name":"nested","version":"1.0.0","main":"index.js","dependencies":{"runtime":"1.0.0"}})
        );
        assert!(!cleaned.ends_with('\n'));
        assert!(
            cleanup_runtime_package_json(&cleaned, false, true, true)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn worker_argument_validation_rejects_extra_arguments() {
        assert!(
            validate_installed_update_worker_arguments(Some("run.json"), Some("1"), &[]).is_ok()
        );
        assert!(
            validate_installed_update_worker_arguments(Some("run.json"), Some("1"), &["x".into()])
                .is_err()
        );
    }
}
