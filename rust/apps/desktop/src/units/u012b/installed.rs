//! Installed-update qualification planning, distribution validation, and signature evidence.

use super::{common::*, runtime::*};
use dsh_prelude::{
    anyhow::{anyhow, bail},
    serde::{Deserialize, Serialize},
    serde_json::{self, Value},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct InstalledUpdateSource {
    pub version: String,
    pub commit: String,
    #[serde(rename = "dirtyFiles")]
    pub dirty_files: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct InstalledUpdateRun {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    pub id: String,
    pub root: String,
    #[serde(rename = "createdAt")]
    pub created_at: String,
    pub source: InstalledUpdateSource,
    pub versions: Vec<String>,
    #[serde(rename = "appId")]
    pub app_id: String,
    #[serde(rename = "productName")]
    pub product_name: String,
    pub environment: String,
    pub origin: String,
    pub bucket: String,
    #[serde(rename = "feedKey")]
    pub feed_key: String,
    #[serde(rename = "binPrefix")]
    pub bin_prefix: String,
}

fn dated_test_version(version: &str) -> bool {
    if !valid_semver(version) || !version.contains('-') {
        return false;
    }
    let Some((_, pre)) = version.split_once('-') else {
        return false;
    };
    if let Some(rest) = pre.strip_prefix("nightly.") {
        return !rest.is_empty()
            && rest
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
    }
    let parts: Vec<_> = pre.split('.').collect();
    parts.len() >= 3
        && parts[parts.len() - 2].len() == 8
        && parts[parts.len() - 2]
            .bytes()
            .all(|byte| byte.is_ascii_digit())
        && !parts[parts.len() - 1].is_empty()
        && !parts[parts.len() - 1].starts_with('0')
        && parts[parts.len() - 1]
            .bytes()
            .all(|byte| byte.is_ascii_digit())
}

pub fn validate_installed_update_versions(versions: &[String]) -> Result<()> {
    if versions.len() != 2
        || versions.iter().any(|version| !dated_test_version(version))
        || compare_semver(&versions[1], &versions[0]) != Some(std::cmp::Ordering::Greater)
    {
        bail!("installed update: two increasing dated test versions are required");
    }
    Ok(())
}

pub async fn read_installed_update_run(path: impl AsRef<Path>) -> Result<InstalledUpdateRun> {
    let path = path.as_ref();
    let run: InstalledUpdateRun =
        serde_json::from_str(&dsh_prelude::tokio::fs::read_to_string(path).await?)
            .map_err(|_| anyhow!("installed update: invalid run manifest"))?;
    let root = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()
        .unwrap_or_else(|_| path.parent().unwrap().to_path_buf());
    if run.schema_version != 1
        || run.id.len() != 24
        || !run
            .id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        || Path::new(&run.root) != root
        || run.environment != "test"
        || run.origin != "https://download-test.deepseek.com"
        || run.bucket != "bj-toc-download-test-1320056602"
        || run.app_id != format!("com.deepseek.dsh.qualification.q{}", run.id)
        || run.product_name != format!("DSH Update Test {}", run.id)
        || run.feed_key
            != format!(
                "dsh-desk/feeds/qualification/{}/win-x64/nightly.yml",
                run.id
            )
        || run.bin_prefix != format!("dsh-desk/bin/qualification/{}/win-x64", run.id)
        || run.versions.len() != 2
    {
        bail!(
            "installed update: manifest identity, location, versions, or test destination changed"
        );
    }
    validate_installed_update_versions(&run.versions)?;
    if !valid_semver(&run.source.version)
        || !(40..=64).contains(&run.source.commit.len())
        || !run
            .source
            .commit
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        || run.created_at.is_empty()
    {
        bail!("installed update: invalid source version, commit, file list, or creation time");
    }
    Ok(run)
}

pub async fn installed_update_file_hash(path: impl AsRef<Path>) -> Result<String> {
    file_sha512_base64(path).await
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct InstalledUpdateSignature {
    pub sha512: String,
    pub valid: bool,
    pub timestamped: bool,
    #[serde(rename = "signerThumbprint")]
    pub signer_thumbprint: String,
    #[serde(rename = "timestampThumbprint")]
    pub timestamp_thumbprint: String,
    #[serde(rename = "updaterVerificationInvoked")]
    pub updater_verification_invoked: bool,
}

/// Validate the PowerShell Authenticode evidence object. The platform-specific
/// invocation remains in the Windows script port in unit u012c; this shared
/// validation is deliberately side-effect free.
pub fn validate_installed_update_signature_output(
    before: &str,
    after: &str,
    updater_invoked: bool,
    stdout: &str,
    stderr: &str,
) -> Result<InstalledUpdateSignature> {
    if !updater_invoked {
        bail!("installed update: updater signature verification was not confirmed");
    }
    let details: Value = serde_json::from_str(stdout)?;
    let valid_hex40 = |key: &str| {
        details
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|value| {
                value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
    };
    if !stderr.is_empty()
        || details.get("valid") != Some(&Value::Bool(true))
        || details.get("timestamped") != Some(&Value::Bool(true))
        || !valid_hex40("signer")
        || !valid_hex40("timestamp")
    {
        bail!("installed update: valid timestamped signature is required");
    }
    if after != before {
        bail!("installed update: file changed during signature verification");
    }
    Ok(InstalledUpdateSignature {
        sha512: before.to_owned(),
        valid: true,
        timestamped: true,
        signer_thumbprint: details["signer"].as_str().unwrap().to_owned(),
        timestamp_thumbprint: details["timestamp"].as_str().unwrap().to_owned(),
        updater_verification_invoked: true,
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct InstalledUpdateBinary {
    pub path: String,
    pub key: String,
    pub size: u64,
    pub sha512: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct InstalledUpdateFeed {
    pub key: String,
    pub url: String,
    pub contents: String,
    pub sha512: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct InstalledUpdateDistribution {
    pub version: String,
    pub bucket: String,
    pub binaries: Vec<InstalledUpdateBinary>,
    pub feed: InstalledUpdateFeed,
    pub verified: String,
    #[serde(rename = "publicationAuthorized")]
    pub publication_authorized: bool,
}

async fn binary(path: &Path, key: String) -> Result<InstalledUpdateBinary> {
    let metadata = dsh_prelude::tokio::fs::metadata(path).await?;
    if !metadata.is_file() || metadata.len() == 0 {
        bail!("installed update: missing or empty binary material");
    }
    let bytes = dsh_prelude::tokio::fs::read(path).await?;
    Ok(InstalledUpdateBinary {
        path: path.to_string_lossy().into_owned(),
        key,
        size: bytes.len() as u64,
        sha512: sha512_base64(&bytes),
    })
}

fn metadata_record(value: &Value) -> Result<&serde_json::Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| anyhow!("installed update: invalid feed metadata"))
}

fn parse_simple_update_yaml(text: &str) -> serde_json::Map<String, Value> {
    let mut output = serde_json::Map::new();
    let mut file = serde_json::Map::new();
    let mut in_file = false;
    for line in text.lines() {
        if !line.starts_with(' ') && line.contains(':') {
            let (key, value) = line.split_once(':').unwrap();
            let key = key.trim().to_owned();
            let value = value.trim();
            if key == "files" && value == "-" {
                in_file = true;
            } else if key == "files" && value.is_empty() {
                // js-yaml writes the sequence on following indented lines.
                in_file = true;
            } else if !value.is_empty() {
                output.insert(key, yaml_value(value));
            }
        } else if in_file {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("- ") {
                if let Some((key, value)) = rest.split_once(':') {
                    file.insert(key.trim().to_owned(), yaml_value(value.trim()));
                }
            } else if let Some((key, value)) = trimmed.split_once(':') {
                file.insert(key.trim().to_owned(), yaml_value(value.trim()));
            }
        }
    }
    if !file.is_empty() {
        output.insert("files".to_owned(), Value::Array(vec![Value::Object(file)]));
    }
    output
}

fn yaml_value(value: &str) -> Value {
    let unquoted = value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
        .unwrap_or(value);
    if let Ok(number) = unquoted.parse::<u64>() {
        Value::from(number)
    } else if let Ok(number) = unquoted.parse::<f64>() {
        serde_json::Number::from_f64(number).map_or(Value::Null, Value::Number)
    } else {
        Value::String(unquoted.to_owned())
    }
}

fn dump_installed_feed(
    version: &str,
    url: &str,
    size: u64,
    sha512: &str,
    release_date: Option<&str>,
) -> String {
    let mut output = format!(
        "version: {version}\nfiles:\n  - url: {}\n    size: {size}\n    sha512: {sha512}\npath: {}\nsha512: {sha512}\n",
        yaml_quote(url),
        yaml_quote(url)
    );
    if let Some(release_date) = release_date {
        output.push_str(&format!("releaseDate: {}\n", yaml_quote(release_date)));
    }
    output
}

pub async fn plan_installed_update_distribution(
    manifest: impl AsRef<Path>,
    version: &str,
) -> Result<InstalledUpdateDistribution> {
    let run = read_installed_update_run(manifest).await?;
    if !run.versions.iter().any(|candidate| candidate == version) {
        bail!("installed update: version is outside the qualification run");
    }
    let directory = Path::new(&run.root).join(version).join("installer");
    let metadata_text =
        dsh_prelude::tokio::fs::read_to_string(directory.join("nightly.yml")).await?;
    let metadata_value = Value::Object(parse_simple_update_yaml(&metadata_text));
    let metadata = metadata_record(&metadata_value)?;
    let files = metadata
        .get("files")
        .and_then(Value::as_array)
        .filter(|files| files.len() == 1)
        .ok_or_else(|| {
            anyhow!(
                "installed update: feed must describe exactly the selected version and installer"
            )
        })?;
    if metadata.get("version").and_then(Value::as_str) != Some(version) {
        bail!("installed update: feed must describe exactly the selected version and installer");
    }
    let info = metadata_record(&files[0])?;
    let filename = format!("deepseek-harness-{version}-win-x64.exe");
    if info.get("url").and_then(Value::as_str) != Some(filename.as_str())
        || metadata
            .get("path")
            .and_then(Value::as_str)
            .is_some_and(|path| path != filename)
    {
        bail!("installed update: feed filename must identify the selected local Windows installer");
    }
    let installer = binary(
        &directory.join(&filename),
        format!("{}/{filename}", run.bin_prefix),
    )
    .await?;
    if info.get("size").and_then(Value::as_u64) != Some(installer.size)
        || info.get("sha512").and_then(Value::as_str) != Some(installer.sha512.as_str())
        || metadata
            .get("sha512")
            .and_then(Value::as_str)
            .is_some_and(|sha| sha != installer.sha512)
    {
        bail!("installed update: installer size or SHA-512 differs from the generated feed");
    }
    let blockmap = binary(
        &directory.join(format!("{filename}.blockmap")),
        format!("{}/{filename}.blockmap", run.bin_prefix),
    )
    .await?;
    let release_date = metadata.get("releaseDate").and_then(Value::as_str);
    if metadata.contains_key("releaseDate") && release_date.is_none_or(|value| value.is_empty()) {
        bail!("installed update: invalid feed release date");
    }
    let url = format!("{}/{}", run.origin, installer.key);
    let contents = dump_installed_feed(
        version,
        &url,
        installer.size,
        &installer.sha512,
        release_date,
    );
    Ok(InstalledUpdateDistribution {
        version: version.to_owned(),
        bucket: run.bucket.clone(),
        binaries: vec![installer, blockmap],
        feed: InstalledUpdateFeed {
            key: run.feed_key.clone(),
            url: format!("{}/{}", run.origin, run.feed_key),
            sha512: sha512_base64(contents.as_bytes()),
            contents,
        },
        verified: "file-integrity-only".to_owned(),
        publication_authorized: false,
    })
}

pub async fn prepare_installed_update_network(
    manifest: impl AsRef<Path>,
    executable: impl AsRef<Path>,
    receipt: impl AsRef<Path>,
) -> Result<PathBuf> {
    let manifest = manifest.as_ref();
    let executable = executable.as_ref();
    let receipt = receipt.as_ref();
    let run = read_installed_update_run(manifest).await?;
    let verification = Path::new(&run.root)
        .join(&run.versions[0])
        .join("verification");
    let receipt_relative =
        normalize_slashes(receipt.strip_prefix(&verification).unwrap_or(receipt));
    if !receipt_relative.starts_with("check-")
        || !receipt_relative.ends_with("/result.json")
        || receipt_relative.contains("..")
    {
        bail!("installed update: version 1 verification receipt is required");
    }
    let result: Value =
        serde_json::from_str(&dsh_prelude::tokio::fs::read_to_string(receipt).await?)?;
    let signature = result
        .get("applicationSignature")
        .cloned()
        .unwrap_or(Value::Null);
    let valid_sha = signature
        .get("sha512")
        .and_then(Value::as_str)
        .is_some_and(|sha| {
            sha.len() == 88
                && sha.ends_with("==")
                && sha[..86]
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
        });
    if result.get("schemaVersion") != Some(&Value::from(1))
        || result.get("runId").and_then(Value::as_str) != Some(run.id.as_str())
        || result.get("version").and_then(Value::as_str) != Some(run.versions[0].as_str())
        || result.get("passed") != Some(&Value::Bool(true))
        || result.pointer("/contents/appId").and_then(Value::as_str) != Some(run.app_id.as_str())
        || result.pointer("/contents/version").and_then(Value::as_str)
            != Some(run.versions[0].as_str())
        || signature.get("valid") != Some(&Value::Bool(true))
        || signature.get("timestamped") != Some(&Value::Bool(true))
        || signature.get("updaterVerificationInvoked") != Some(&Value::Bool(true))
        || !valid_sha
    {
        bail!("installed update: successful identity and signature verification is required");
    }
    if !executable.is_absolute()
        || executable.file_name().map(|name| name.to_string_lossy())
            != Some(format!("{}.exe", run.product_name).into())
        || !dsh_prelude::tokio::fs::symlink_metadata(executable)
            .await?
            .is_file()
    {
        bail!(
            "installed update: installed test executable path or bytes do not match verification"
        );
    }
    let installed = dsh_prelude::tokio::fs::canonicalize(executable).await?;
    let root = dsh_prelude::tokio::fs::canonicalize(&run.root).await?;
    let signature_sha = signature["sha512"].as_str().unwrap();
    if path_inside(&root, &installed)
        || installed_update_file_hash(&installed).await? != signature_sha
    {
        bail!(
            "installed update: installed test executable path or bytes do not match verification"
        );
    }
    let decoded = base64_decode(signature_sha)?;
    let directory = Path::new(&run.root).join("network-fault");
    dsh_prelude::tokio::fs::create_dir(&directory).await?;
    let path = directory.join("plan.json");
    let plan = serde_json::json!({
        "schemaVersion": 1,
        "runId": run.id,
        "executable": installed,
        "sha512Hex": hex_encode(&decoded).to_uppercase(),
        "ruleName": format!("DSH-Update-Qualification-{}", run.id),
        "manifest": manifest.canonicalize().unwrap_or_else(|_| manifest.to_path_buf()),
        "receipt": receipt.canonicalize().unwrap_or_else(|_| receipt.to_path_buf()),
        "receiptSha512": installed_update_file_hash(receipt).await?,
        "networkChanged": false,
    });
    write_exclusive(
        &path,
        &format!("{}\n", serde_json::to_string_pretty(&plan)?),
    )
    .await?;
    Ok(path)
}

pub async fn prepare_installed_update_runtime(
    manifest: impl AsRef<Path>,
    source_root: impl AsRef<Path>,
) -> Result<Value> {
    let manifest = manifest.as_ref();
    let source_root = source_root.as_ref();
    let run = read_installed_update_run(manifest).await?;
    let receipt = Path::new(&run.root).join("runtime-preparation");
    dsh_prelude::tokio::fs::create_dir(&receipt).await?;
    write_exclusive(
        receipt.join("started.json"),
        &format!("{}\n", serde_json::to_string(&serde_json::json!({
            "sourceRoot": source_root,
            "time": dsh_prelude::chrono::Utc::now().to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true),
        }))?),
    )
    .await?;
    let mut results = Vec::new();
    let work = async {
        let host_target = Target::new(std::env::consts::OS, std::env::consts::ARCH);
        let source = verify_desktop_runtime(source_root, &run.source.version, &host_target).await?;
        let source_hash = sha256_hex(
            &dsh_prelude::tokio::fs::read(source_root.join("desktop-runtime.json")).await?,
        );
        write_exclusive(
            receipt.join("source.json"),
            &format!(
                "{}\n",
                serde_json::to_string(
                    &serde_json::json!({"sourceHash":source_hash,"version":run.source.version})
                )?
            ),
        )
        .await?;
        let release_names: std::collections::HashSet<_> = source
            .shared_packages
            .iter()
            .filter(|entry| {
                entry.version == run.source.version
                    && (entry.name == "@deepseek-ai/dsh"
                        || entry.name.starts_with("@deepseek-ai/dsh-"))
            })
            .map(|entry| entry.name.clone())
            .collect();
        for version in &run.versions {
            let directory = Path::new(&run.root).join(version);
            dsh_prelude::tokio::fs::create_dir(&directory).await?;
            let runtime = directory.join("dsh");
            copy_dir_recursive(source_root, &runtime)?;
            let mut package_paths = vec![runtime.join("package.json")];
            package_paths.extend(
                source
                    .shared_packages
                    .iter()
                    .filter(|entry| release_names.contains(&entry.name))
                    .map(|entry| {
                        runtime_path(&runtime, &entry.path)
                            .unwrap()
                            .join("package.json")
                    }),
            );
            for path in package_paths {
                if !path.exists() {
                    continue;
                }
                let mut metadata: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
                metadata["version"] = Value::String(version.clone());
                for field in [
                    "dependencies",
                    "devDependencies",
                    "peerDependencies",
                    "optionalDependencies",
                ] {
                    if let Some(dependencies) =
                        metadata.get_mut(field).and_then(Value::as_object_mut)
                    {
                        for (name, value) in dependencies.iter_mut() {
                            if release_names.contains(name)
                                && value.as_str() == Some(run.source.version.as_str())
                            {
                                *value = Value::String(version.clone());
                            }
                        }
                    }
                }
                fs::write(
                    path,
                    format!("{}\n", serde_json::to_string_pretty(&metadata)?),
                )?;
            }
            let target = Target::new(&source.platform, &source.arch);
            let names: Vec<String> = source
                .shared_packages
                .iter()
                .map(|entry| entry.name.clone())
                .collect();
            write_desktop_runtime(
                &runtime,
                DesktopRelease {
                    version: version.clone(),
                    ..source.release.clone()
                },
                &names,
                &target,
            )?;
            let verified = verify_desktop_runtime(&runtime, version, &target).await?;
            results.push(serde_json::json!({
                "version": version,
                "runtime": runtime,
                "files": verified.files.len(),
                "sharedPackages": verified.shared_packages.len(),
                "descriptorSha256": sha256_hex(&fs::read(runtime.join("desktop-runtime.json"))?),
            }));
        }
        verify_desktop_runtime(source_root, &run.source.version, &host_target).await?;
        if sha256_hex(&fs::read(source_root.join("desktop-runtime.json"))?) != source_hash {
            bail!("installed update: source runtime changed during qualification preparation");
        }
        let result = serde_json::json!({
            "schemaVersion": 1,
            "sourceHash": source_hash,
            "versions": results,
            "signed": false,
            "bootTested": false,
        });
        write_exclusive(
            receipt.join("result.json"),
            &format!("{}\n", serde_json::to_string_pretty(&result)?),
        )
        .await?;
        Ok(result)
    }
    .await;
    if work.is_err() {
        let failed = serde_json::json!({
            "failed": true,
            "time": dsh_prelude::chrono::Utc::now().to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true),
            "completedVersions": results.len(),
            "retryAllowed": false,
        });
        let _ = write_exclusive(
            receipt.join("failed.json"),
            &format!("{}\n", serde_json::to_string_pretty(&failed)?),
        )
        .await;
    }
    work
}

fn copy_dir_recursive(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        let metadata = entry.metadata()?;
        if metadata.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if metadata.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub async fn create_installed_update_builder_config(
    manifest: impl AsRef<Path>,
    version: &str,
    environment: &Environment,
) -> Result<Value> {
    let run = read_installed_update_run(manifest).await?;
    if !run.versions.iter().any(|candidate| candidate == version) {
        bail!("installed update: package version is outside the qualification run");
    }
    if environment
        .get("DSH_DESKTOP_AUTO_UPDATE_ENV")
        .map(String::as_str)
        != Some("test")
        || environment.get("DSH_DESKTOP_UNSIGNED").map(String::as_str) == Some("1")
        || environment.get("DOWNLOAD_TEST_ORIGIN").map(String::as_str) != Some(run.origin.as_str())
        || environment
            .get("DOWNLOAD_TEST_COS_BUCKET")
            .map(String::as_str)
            != Some(run.bucket.as_str())
    {
        bail!(
            "installed update: signed ordinary-update qualification requires matching test deployment settings"
        );
    }
    let dsh = Path::new(&run.root).join(version).join("dsh");
    verify_desktop_runtime(&dsh, version, &Target::new("win32", "x64")).await?;
    let feed_base = run
        .feed_key
        .strip_suffix("nightly.yml")
        .unwrap_or(&run.feed_key);
    Ok(serde_json::json!({
        "productName": run.product_name,
        "directories": { "output": Path::new(&run.root).join(version).join("installer") },
        "extraMetadata": {
            "name": format!("dsh-update-test-{}", run.id),
            "version": version,
            "main": "qualification-bootstrap.mjs",
        },
        "files": [
            { "from": Path::new(&run.root).join("application"), "to": ".", "filter": [
                "lib/*.js", "lib/*.cjs", "lib/welcome/design-platform.css", "renderer/**/*",
                "qualification-bootstrap.mjs", "installed-update-identity.mjs"
            ]},
            "package.json",
            { "from": dsh, "to": "dsh", "filter": ["**/*"] },
            { "from": dsh.join("node_modules"), "to": "dsh/node_modules", "filter": ["**/*"] },
        ],
        "publish": [{ "provider": "generic", "url": format!("{run}{feed_base}", run = run.origin), "channel": "nightly" }],
    }))
}

/// Caller-injected bridge to the updater implementation's signature verifier.
/// It receives the JSON publisher configuration path and immutable executable path.
#[dsh_prelude::async_trait]
pub trait InstalledUpdaterVerifier: Send + Sync {
    async fn verify(&self, config: &Path, file: &Path) -> Result<bool>;
}

pub async fn verify_installed_update_signature(
    file: impl AsRef<Path>,
    publisher: &str,
    directory: impl AsRef<Path>,
    updater: &dyn InstalledUpdaterVerifier,
) -> Result<InstalledUpdateSignature> {
    if !cfg!(windows) {
        bail!("installed update: signature verification requires Windows");
    }
    let file = file.as_ref();
    let directory = directory.as_ref();
    let before = installed_update_file_hash(file).await?;
    let config = directory.join("signature-config.json");
    write_exclusive_sync(
        &config,
        &format!(
            "{}\n",
            serde_json::to_string(&serde_json::json!({"publisherName":[publisher]}))?
        ),
        Some(0o600),
    )?;
    if !updater.verify(&config, file).await? {
        bail!("installed update: updater signature verification was not confirmed");
    }
    let command = "$ErrorActionPreference=\"Stop\"; $s=Get-AuthenticodeSignature -LiteralPath $env:DSH_VERIFY_FILE; [pscustomobject]@{valid=($s.Status -eq \"Valid\");timestamped=($null -ne $s.TimeStamperCertificate);signer=$s.SignerCertificate.Thumbprint;timestamp=$s.TimeStamperCertificate.Thumbprint}|ConvertTo-Json -Compress";
    let environment = std::env::vars()
        .filter(|(name, _)| {
            let upper = name.to_ascii_uppercase();
            !(upper.contains("KEY")
                || upper.contains("SECRET")
                || upper.contains("TOKEN")
                || upper.contains("PASSWORD")
                || upper == "NODE_OPTIONS"
                || upper == "NODE_PATH"
                || upper == "PSMODULEPATH")
        })
        .collect::<Environment>();
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", command])
        .env_clear()
        .envs(environment)
        .env("DSH_VERIFY_FILE", file)
        .output()?;
    if !output.status.success() {
        bail!("installed update: valid timestamped signature is required");
    }
    let after = installed_update_file_hash(file).await?;
    validate_installed_update_signature_output(
        &before,
        &after,
        true,
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
    )
}
