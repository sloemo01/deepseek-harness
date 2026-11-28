//! Validation and publication planning for packaged Desktop update artifacts.

use super::support::{
    DesktopPackageTargetName, DesktopUpdateEnvironment, Environment, Result,
    desktop_build_record_filename, desktop_latest_installer_filename, desktop_target_build_paths,
    desktop_update_metadata_filename, resolve_desktop_upload_config,
    validate_desktop_build_version,
};
use base64::Engine;
use dsh_prelude::{
    serde::{Deserialize, Serialize},
    serde_json::{Map, Value},
    yaml_rust2::{Yaml, YamlLoader},
};
use sha2::{Digest, Sha512};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default)]
pub struct DesktopUploadPlanOptions {
    /// Publish only the installer at its fixed download URL.
    pub latest: bool,
    /// Percentage of installations eligible for this publication.
    pub staging_percentage: Option<f64>,
    pub environment: Option<Environment>,
    pub repository_root: Option<PathBuf>,
    pub app_root: Option<PathBuf>,
    pub artifacts_root: Option<PathBuf>,
    /// Original product version from a verified retained build.
    pub packaged_product_version: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DesktopUploadArtifact {
    pub path: String,
    pub filename: String,
    pub key: String,
    #[serde(rename = "contentType")]
    pub content_type: String,
    #[serde(rename = "contentDisposition", skip_serializing_if = "Option::is_none")]
    pub content_disposition: Option<String>,
    #[serde(rename = "channelMetadata")]
    pub channel_metadata: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contents: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DesktopUploadPlan {
    pub environment: DesktopUpdateEnvironment,
    pub target: DesktopPackageTargetName,
    pub version: String,
    #[serde(rename = "publicUrl")]
    pub public_url: String,
    pub bucket: String,
    #[serde(rename = "secretIdEnvName")]
    pub secret_id_env_name: String,
    #[serde(rename = "secretKeyEnvName")]
    pub secret_key_env_name: String,
    pub artifacts: Vec<DesktopUploadArtifact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dirty: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct UpdateFileInfo {
    filename: String,
    size: u64,
    sha512: String,
}

fn object<'a>(value: &'a Value, label: &str) -> Result<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| format!("desktop upload: {label} must be an object"))
}

fn string_field(value: Option<&Value>, label: &str) -> Result<String> {
    match value.and_then(Value::as_str) {
        Some(text) if !text.is_empty() => Ok(text.to_string()),
        _ => Err(format!(
            "desktop upload: {label} must be a non-empty string"
        )),
    }
}

fn number_field(value: Option<&Value>, label: &str) -> Result<u64> {
    match value.and_then(Value::as_u64) {
        Some(number) if number > 0 => Ok(number),
        _ => Err(format!(
            "desktop upload: {label} must be a positive integer"
        )),
    }
}

fn read_json_file(path: &Path, label: &str) -> Result<Map<String, Value>> {
    let text = fs::read_to_string(path).map_err(|error| {
        format!(
            "desktop upload: cannot read {label} at {}: {error}",
            path.display()
        )
    })?;
    let parsed: Value = dsh_prelude::serde_json::from_str(&text).map_err(|error| {
        format!(
            "desktop upload: cannot read {label} at {}: {error}",
            path.display()
        )
    })?;
    object(&parsed, label).cloned()
}

fn manifest_version(path: &Path, label: &str) -> Result<String> {
    let manifest = read_json_file(path, label)?;
    string_field(manifest.get("version"), &format!("{label}.version"))
}

fn update_file_info(value: &Value, label: &str, expected_filename: &str) -> Result<UpdateFileInfo> {
    let info = object(value, label)?;
    let filename = string_field(
        info.get("url").or_else(|| info.get("path")),
        &format!("{label}.url"),
    )?;
    if filename
        != Path::new(&filename)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
        || filename != expected_filename
    {
        return Err(format!(
            "desktop upload: {label} must reference {expected_filename}, received {filename}"
        ));
    }
    Ok(UpdateFileInfo {
        filename,
        size: number_field(info.get("size"), &format!("{label}.size"))?,
        sha512: string_field(info.get("sha512"), &format!("{label}.sha512"))?,
    })
}

pub fn sha512_base64(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)
        .map_err(|error| format!("desktop upload: cannot read {}: {error}", path.display()))?;
    let mut hash = Sha512::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("desktop upload: cannot read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(hash.finalize()))
}

fn verify_checksummed_artifact(artifacts_root: &Path, info: &UpdateFileInfo) -> Result<PathBuf> {
    let path = artifacts_root.join(&info.filename);
    let details = fs::metadata(&path)
        .ok()
        .filter(|metadata| metadata.is_file());
    let Some(details) = details else {
        return Err(format!(
            "desktop upload: missing artifact {}",
            path.display()
        ));
    };
    if details.len() != info.size {
        return Err(format!(
            "desktop upload: {} size {} does not match update metadata {}",
            info.filename,
            details.len(),
            info.size
        ));
    }
    let actual = sha512_base64(&path)?;
    if actual != info.sha512 {
        return Err(format!(
            "desktop upload: {} SHA-512 does not match update metadata",
            info.filename
        ));
    }
    Ok(path)
}

fn require_artifact(artifacts_root: &Path, filename: &str) -> Result<PathBuf> {
    let path = artifacts_root.join(filename);
    let valid = fs::metadata(&path)
        .ok()
        .is_some_and(|metadata| metadata.is_file() && metadata.len() > 0);
    if !valid {
        return Err(format!(
            "desktop upload: missing or empty artifact {}",
            path.display()
        ));
    }
    Ok(path)
}

fn upload_artifact(
    path: &Path,
    key_prefix: &str,
    content_type: &str,
    channel_metadata: bool,
) -> DesktopUploadArtifact {
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_string();
    DesktopUploadArtifact {
        path: path.to_string_lossy().into_owned(),
        key: format!("{key_prefix}/{filename}"),
        filename,
        content_type: content_type.to_string(),
        content_disposition: None,
        channel_metadata,
        contents: None,
    }
}

fn yaml_to_json(value: &Yaml, label: &str) -> Result<Value> {
    match value {
        Yaml::Null => Ok(Value::Null),
        Yaml::Boolean(value) => Ok(Value::Bool(*value)),
        Yaml::Integer(value) => Ok(Value::Number((*value).into())),
        Yaml::Real(value) => {
            let number = value.parse::<f64>().map_err(|_| {
                format!("desktop upload: {label} holds a number JSON cannot represent")
            })?;
            dsh_prelude::serde_json::Number::from_f64(number)
                .map(Value::Number)
                .ok_or_else(|| format!("desktop upload: {label} holds a non-finite number"))
        }
        Yaml::String(value) => Ok(Value::String(value.clone())),
        Yaml::Array(values) => values
            .iter()
            .map(|item| yaml_to_json(item, label))
            .collect::<Result<Vec<_>>>()
            .map(Value::Array),
        Yaml::Hash(hash) => {
            let mut object = Map::new();
            for (key, item) in hash {
                let Yaml::String(key) = key else {
                    return Err(format!(
                        "desktop upload: {label} holds a non-string mapping key"
                    ));
                };
                object.insert(key.clone(), yaml_to_json(item, label)?);
            }
            Ok(Value::Object(object))
        }
        Yaml::Alias(_) | Yaml::BadValue => Err(format!(
            "desktop upload: {label} holds a value JSON cannot represent"
        )),
    }
}

fn yaml_needs_quotes(text: &str) -> bool {
    if text.is_empty() || text.starts_with(' ') || text.ends_with(' ') {
        return true;
    }
    if text.starts_with(|character: char| {
        matches!(
            character,
            '&' | '*' | '?' | '|' | '-' | '<' | '>' | '=' | '!' | '%' | '@'
        )
    }) {
        return true;
    }
    if text.contains(|character: char| {
        matches!(
            character,
            ':' | '{' | '}' | '[' | ']' | ',' | '#' | '`' | '"' | '\''
        )
    }) {
        // js-yaml permits a colon in a plain scalar unless it is followed by
        // whitespace. URL schemes are the dominant use here, so retain them.
        let colon_only = text.chars().all(|character| {
            !matches!(
                character,
                '{' | '}' | '[' | ']' | ',' | '#' | '`' | '"' | '\''
            )
        }) && !text.contains(": ")
            && !text.ends_with(':');
        if !colon_only {
            return true;
        }
    }
    matches!(
        text.to_ascii_lowercase().as_str(),
        "null" | "~" | "true" | "false" | "yes" | "no" | "on" | "off"
    ) || text.parse::<f64>().is_ok()
}

fn yaml_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn fold_yaml_text(text: &str, continuation_indent: usize) -> Vec<String> {
    // js-yaml's folded style wraps at spaces. Long URLs and base64 digests in
    // Desktop update metadata have no spaces, so they remain a single long
    // continuation line exactly as in the oracle snapshots.
    let width = 80usize.saturating_sub(continuation_indent).max(20);
    let mut output = Vec::new();
    for logical in text.split('\n') {
        let mut rest = logical;
        while rest.len() > width {
            let window = &rest[..width.min(rest.len())];
            let break_at = window.rfind(' ').or_else(|| {
                rest[width.min(rest.len())..]
                    .find(' ')
                    .map(|index| width + index)
            });
            match break_at {
                Some(index) if index > 0 => {
                    output.push(rest[..index].to_string());
                    rest = rest[index + 1..].trim_start();
                }
                _ => {
                    output.push(rest.to_string());
                    rest = "";
                }
            }
        }
        if !rest.is_empty() || logical.is_empty() {
            output.push(rest.to_string());
        }
    }
    output
}

fn render_yaml_scalar(
    prefix: &str,
    value: &Value,
    continuation_indent: usize,
    lines: &mut Vec<String>,
) {
    match value {
        Value::String(text) => {
            if !yaml_needs_quotes(text) && prefix.len() + text.len() > 80 {
                lines.push(format!("{prefix}>-"));
                for line in fold_yaml_text(text, continuation_indent) {
                    lines.push(format!("{}{}", " ".repeat(continuation_indent), line));
                }
            } else if yaml_needs_quotes(text) {
                lines.push(format!("{prefix}{}", yaml_quote(text)));
            } else {
                lines.push(format!("{prefix}{text}"));
            }
        }
        Value::Number(number) => lines.push(format!("{prefix}{number}")),
        Value::Bool(boolean) => lines.push(format!("{prefix}{boolean}")),
        Value::Null => lines.push(format!("{prefix}null")),
        Value::Array(_) | Value::Object(_) => unreachable!(),
    }
}

fn render_yaml_mapping(map: &Map<String, Value>, indent: usize, lines: &mut Vec<String>) {
    for (key, value) in map {
        render_yaml_entry(key, value, indent, None, lines);
    }
}

fn render_yaml_entry(
    key: &str,
    value: &Value,
    indent: usize,
    sequence_prefix: Option<&str>,
    lines: &mut Vec<String>,
) {
    let leading = match sequence_prefix {
        Some(prefix) => format!("{}{}", " ".repeat(indent), prefix),
        None => " ".repeat(indent),
    };
    let prefix = format!("{leading}{key}: ");
    match value {
        Value::Object(object) if !object.is_empty() => {
            lines.push(format!("{leading}{key}:"));
            let child_indent = indent + sequence_prefix.map_or(2, |prefix| prefix.len() + 2);
            render_yaml_mapping(object, child_indent, lines);
        }
        Value::Array(array) if !array.is_empty() => {
            lines.push(format!("{leading}{key}:"));
            let child_indent = indent + sequence_prefix.map_or(2, |prefix| prefix.len() + 2);
            render_yaml_array(array, child_indent, lines);
        }
        Value::Object(_) => lines.push(format!("{prefix}{{}}")),
        Value::Array(_) => lines.push(format!("{prefix}[]")),
        _ => {
            let key_indent = indent + sequence_prefix.map_or(0, str::len);
            render_yaml_scalar(&prefix, value, key_indent + 2, lines);
        }
    }
}

fn render_yaml_array(array: &[Value], indent: usize, lines: &mut Vec<String>) {
    for item in array {
        match item {
            Value::Object(object) if !object.is_empty() => {
                let mut first = true;
                for (key, value) in object {
                    if first {
                        render_yaml_entry(key, value, indent, Some("- "), lines);
                        first = false;
                    } else {
                        render_yaml_entry(key, value, indent + 2, None, lines);
                    }
                }
            }
            Value::Array(nested) if !nested.is_empty() => {
                lines.push(format!("{}-", " ".repeat(indent)));
                render_yaml_array(nested, indent + 2, lines);
            }
            Value::Object(_) => lines.push(format!("{}- {{}}", " ".repeat(indent))),
            Value::Array(_) => lines.push(format!("{}- []", " ".repeat(indent))),
            _ => {
                let prefix = format!("{}- ", " ".repeat(indent));
                render_yaml_scalar(&prefix, item, indent + 2, lines);
            }
        }
    }
}

fn dump_js_yaml(value: &Value) -> String {
    let mut lines = Vec::new();
    match value {
        Value::Object(object) => render_yaml_mapping(object, 0, &mut lines),
        Value::Array(array) => render_yaml_array(array, 0, &mut lines),
        _ => render_yaml_scalar("", value, 2, &mut lines),
    }
    let mut output = lines.join("\n");
    output.push('\n');
    output
}

fn load_update_metadata(path: &Path, label: &str) -> Result<Value> {
    let source = fs::read_to_string(path).map_err(|error| {
        format!(
            "desktop upload: cannot read update metadata at {}: {error}",
            path.display()
        )
    })?;
    let documents = YamlLoader::load_from_str(&source).map_err(|error| {
        format!(
            "desktop upload: cannot read update metadata at {}: {error}",
            path.display()
        )
    })?;
    if documents.len() != 1 {
        return Err(format!(
            "desktop upload: cannot read update metadata at {}: expected one YAML document",
            path.display()
        ));
    }
    yaml_to_json(&documents[0], label)
}

fn dump_yaml(value: &Value) -> String {
    dump_js_yaml(value)
}

/// Validate the completed package record, dsh version, update metadata,
/// hashes, and target files before any network upload begins.
///
/// This is intentionally synchronous inside an `async fn`: packaging scripts
/// in the oracle perform local filesystem validation and no overlapping I/O.
pub async fn create_desktop_upload_plan(
    target_name: DesktopPackageTargetName,
    options: DesktopUploadPlanOptions,
) -> Result<DesktopUploadPlan> {
    let environment = options
        .environment
        .unwrap_or_else(super::support::process_environment);
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repository_root = options
        .repository_root
        .unwrap_or_else(|| manifest_dir.join("../.."));
    let app_root = options
        .app_root
        .unwrap_or_else(|| manifest_dir.to_path_buf());
    let artifacts_root = match options.artifacts_root {
        Some(root) => root,
        None => desktop_target_build_paths(target_name, &environment)?.artifacts,
    };
    let dsh_version = match options.packaged_product_version.clone() {
        Some(version) => version,
        None => manifest_version(&repository_root.join("package.json"), "dsh package")?,
    };
    let desktop_version = match options.packaged_product_version.clone() {
        Some(version) => version,
        None => manifest_version(&app_root.join("package.json"), "desktop package")?,
    };
    if dsh_version != desktop_version {
        return Err(format!(
            "desktop upload: desktop version {desktop_version} does not match current dsh version {dsh_version}"
        ));
    }

    let update =
        resolve_desktop_upload_config(&environment, target_name.platform(), target_name.arch())?;
    let build_record = read_json_file(
        &artifacts_root.join(desktop_build_record_filename(target_name)),
        &format!("{} package completion record", target_name.as_str()),
    )?;
    let label = format!("{} package completion record", target_name.as_str());
    let recorded_version = string_field(build_record.get("version"), &format!("{label}.version"))?;
    let build_version = validate_desktop_build_version(&recorded_version, &dsh_version).map_err(|error| {
        format!(
            "desktop upload: {} package completion record holds {recorded_version}, which is not a build of dsh {dsh_version}: {error}",
            target_name.as_str()
        )
    })?;
    let schema_matches = build_record.get("schemaVersion") == Some(&Value::from(1));
    let target_matches =
        build_record.get("target").and_then(Value::as_str) == Some(target_name.as_str());
    let channel_matches = build_record
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or("nightly")
        == update.update.channel.as_str();
    let environment_matches = build_record.get("environment").and_then(Value::as_str)
        == Some(update.update.environment.as_str());
    let url_matches = build_record.get("publicUrl").and_then(Value::as_str)
        == Some(update.update.public_url.as_str());
    if !(schema_matches && target_matches && channel_matches && environment_matches && url_matches)
    {
        return Err(format!(
            "desktop upload: {} package completion record for {build_version} does not match the {} update destination",
            target_name.as_str(),
            update.update.environment.as_str()
        ));
    }

    let metadata_filename = desktop_update_metadata_filename(
        &build_version,
        target_name.platform(),
        &update.update.channel,
    )?;
    let metadata_path = artifacts_root.join(&metadata_filename);
    let metadata_value = load_update_metadata(&metadata_path, &metadata_filename)?;
    let metadata = object(&metadata_value, &metadata_filename)?.clone();
    let metadata_version = string_field(
        metadata.get("version"),
        &format!("{metadata_filename}.version"),
    )?;
    if metadata_version != build_version {
        return Err(format!(
            "desktop upload: {metadata_filename} version {metadata_version} does not match published version {build_version}"
        ));
    }
    let files = metadata.get("files").and_then(Value::as_array);
    if files.is_none_or(|files| files.len() != 1) {
        return Err(format!(
            "desktop upload: {metadata_filename}.files must contain exactly one target update file"
        ));
    }
    let files = files.expect("checked above");

    let base = format!(
        "deepseek-harness-{build_version}-{}-{}",
        target_name.os(),
        target_name.arch()
    );
    let updater_extension = if target_name.platform() == "darwin" {
        "zip"
    } else {
        "exe"
    };
    let updater_info = update_file_info(
        &files[0],
        &format!("{metadata_filename}.files[0]"),
        &format!("{base}.{updater_extension}"),
    )?;
    let updater_path = verify_checksummed_artifact(&artifacts_root, &updater_info)?;
    let mut artifacts = Vec::new();
    let binary_prefix = &update.update.binary_key_prefix;
    let installer_artifact;

    if target_name.platform() == "darwin" {
        let dmg_path = require_artifact(&artifacts_root, &format!("{base}.dmg"))?;
        let blockmap_path = require_artifact(&artifacts_root, &format!("{base}.zip.blockmap"))?;
        installer_artifact = upload_artifact(
            &dmg_path,
            binary_prefix,
            "application/x-apple-diskimage",
            false,
        );
        artifacts.push(installer_artifact.clone());
        artifacts.push(upload_artifact(
            &updater_path,
            binary_prefix,
            "application/zip",
            false,
        ));
        artifacts.push(upload_artifact(
            &blockmap_path,
            binary_prefix,
            "application/octet-stream",
            false,
        ));
    } else {
        let blockmap_path = require_artifact(&artifacts_root, &format!("{base}.exe.blockmap"))?;
        installer_artifact = upload_artifact(
            &updater_path,
            binary_prefix,
            "application/vnd.microsoft.portable-executable",
            false,
        );
        artifacts.push(installer_artifact.clone());
        artifacts.push(upload_artifact(
            &blockmap_path,
            binary_prefix,
            "application/octet-stream",
            false,
        ));
    }

    let payload_url = format!(
        "{}/{binary_prefix}/{}",
        update.update.origin, updater_info.filename
    );
    let mut published = metadata.clone();
    if let Some(staging) = options.staging_percentage {
        published.insert(
            "stagingPercentage".to_string(),
            dsh_prelude::serde_json::Number::from_f64(staging)
                .map(Value::Number)
                .ok_or_else(|| "desktop upload: stagingPercentage must be finite".to_string())?,
        );
    }
    let mut file = object(&files[0], &format!("{metadata_filename}.files[0]"))?.clone();
    file.insert("url".to_string(), Value::String(payload_url.clone()));
    published.insert("files".to_string(), Value::Array(vec![Value::Object(file)]));
    if published.contains_key("path") {
        published.insert("path".to_string(), Value::String(payload_url));
    }
    let mut channel_artifact = upload_artifact(
        &metadata_path,
        &update.update.key_prefix,
        "application/yaml",
        true,
    );
    channel_artifact.contents = Some(dump_yaml(&Value::Object(published)));
    artifacts.push(channel_artifact);

    let latest_filename = desktop_latest_installer_filename(target_name);
    let latest_key = format!("desktop/{latest_filename}");
    let artifacts = if options.latest {
        let mut artifact = installer_artifact;
        artifact.content_disposition =
            Some(format!("attachment; filename=\"{}\"", artifact.filename));
        artifact.filename = latest_filename;
        artifact.key = latest_key.clone();
        vec![artifact]
    } else {
        artifacts
    };
    Ok(DesktopUploadPlan {
        environment: update.update.environment,
        target: target_name,
        version: build_version,
        public_url: if options.latest {
            format!("{}/{latest_key}", update.update.origin)
        } else {
            update.update.public_url
        },
        bucket: update.bucket,
        secret_id_env_name: update.secret_id_env_name,
        secret_key_env_name: update.secret_key_env_name,
        artifacts,
        commit: build_record
            .get("commit")
            .and_then(Value::as_str)
            .map(str::to_string),
        dirty: build_record.get("dirty").and_then(Value::as_bool),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tempdir() -> PathBuf {
        let unique = format!(
            "dsh-upload-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn validates_and_orders_windows_upload_plan() {
        futures::executor::block_on(async {
            let root = tempdir();
            let repository = root.join("repository");
            let app = repository.join("apps/desktop");
            let artifacts = app.join("artifacts");
            fs::create_dir_all(&artifacts).unwrap();
            fs::write(repository.join("package.json"), "{\"version\":\"1.2.3\"}\n").unwrap();
            fs::write(app.join("package.json"), "{\"version\":\"1.2.3\"}\n").unwrap();
            let origin = "https://updates.example.com";
            let release = "0123456789abcdef0123456789abcdef";
            fs::write(artifacts.join("win-x64-release.json"), format!(
                "{{\"schemaVersion\":1,\"channel\":\"nightly\",\"target\":\"win-x64\",\"version\":\"1.2.3\",\"environment\":\"test\",\"publicUrl\":\"{origin}/dsh-desk/{release}/feeds/win-x64/\"}}\n"
            )).unwrap();
            let exe = b"signed executable";
            let exe_name = "deepseek-harness-1.2.3-win-x64.exe";
            fs::write(artifacts.join(exe_name), exe).unwrap();
            fs::write(artifacts.join(format!("{exe_name}.blockmap")), "blockmap").unwrap();
            let digest = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(exe));
            fs::write(artifacts.join("nightly.yml"), format!(
                "version: 1.2.3\npath: {exe_name}\nfiles:\n  - url: {exe_name}\n    size: {}\n    sha512: {digest}\n",
                exe.len()
            )).unwrap();
            let environment = Environment::from([
                ("DSH_DESKTOP_AUTO_UPDATE_ENV".into(), "test".into()),
                ("DOWNLOAD_TEST_ORIGIN".into(), origin.into()),
                ("DOWNLOAD_TEST_RELEASE_ID".into(), release.into()),
                ("DOWNLOAD_TEST_COS_BUCKET".into(), "bucket".into()),
            ]);
            let plan = create_desktop_upload_plan(
                DesktopPackageTargetName::WinX64,
                DesktopUploadPlanOptions {
                    environment: Some(environment),
                    repository_root: Some(repository),
                    app_root: Some(app),
                    artifacts_root: Some(artifacts),
                    ..DesktopUploadPlanOptions::default()
                },
            )
            .await
            .unwrap();
            assert_eq!(plan.artifacts.len(), 3);
            assert_eq!(plan.artifacts[2].filename, "nightly.yml");
            assert!(plan.artifacts[2].channel_metadata);
            let download = format!(
                "{origin}/dsh-desk/{release}/bin/win-x64/deepseek-harness-1.2.3-win-x64.exe"
            );
            assert_eq!(
                plan.artifacts[2].contents.as_ref().unwrap(),
                &format!(
                    "version: 1.2.3\npath: >-\n  {download}\nfiles:\n  - url: >-\n      {download}\n    size: {}\n    sha512: >-\n      {digest}\n",
                    exe.len()
                )
            );
            let _ = fs::remove_dir_all(root);
        });
    }
}
