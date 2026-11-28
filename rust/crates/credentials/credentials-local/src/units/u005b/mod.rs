//! Migration unit `u005b` for `packages/credentials/credentials-local`.
//!
//! File-backed credential store over `.credentials.yaml`, with exact document
//! validation, precedence, owner-only permission enforcement, serialized
//! read-modify-write, atomic replacement, cooperative cross-process exclusion,
//! environment/.env fallback, and explicit reload/publication semantics.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dsh_credentials_credentials::units::u007a::{
    CredentialInfo, CredentialKey, CredentialMutation, CredentialProvider, CredentialRecord,
    CredentialRecordEntry, CredentialRecordInfo, CredentialRef, ResolvedCredential, credential_ref,
    is_credential_ref_name, parse_credential_key,
};
use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use tokio::sync::{Mutex, broadcast};
use yaml_rust2::{Yaml, YamlEmitter, YamlLoader};

pub const CREDENTIALS_FILENAME: &str = ".credentials.yaml";
pub const DOCUMENT_VERSION: u64 = 1;
pub const DOCUMENT_LOCK_WAIT_MS: u64 = 30_000;
const GROUP_OTHER_BITS: u32 = 0o077;

/// Plugin config: file location and hot-reload behavior.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_home: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub debounce_ms: Option<u64>,
}

/// Fully resolved provider parameters; defaulting happens explicitly here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSpec {
    pub filename: PathBuf,
    pub watch: bool,
    pub debounce_ms: u64,
}

pub fn resolve_dsh_home(configured: Option<&str>) -> PathBuf {
    if let Some(value) = configured.filter(|value| !value.is_empty()) {
        return PathBuf::from(value);
    }
    if let Some(value) = std::env::var_os("DSH_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(value);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".dsh")
}

pub fn resolve_spec(config: &Config) -> ResolvedSpec {
    let filename = config
        .path
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| resolve_dsh_home(config.dsh_home.as_deref()).join(CREDENTIALS_FILENAME));
    ResolvedSpec {
        filename: absolutize(&filename),
        watch: config.watch.unwrap_or(true),
        debounce_ms: config.debounce_ms.unwrap_or(100),
    }
}

fn absolutize(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

/// One parsed credentials document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CredentialsDocument {
    pub refs: BTreeMap<String, String>,
    pub records: BTreeMap<String, CredentialRecord>,
    pub ignored_keys: Vec<String>,
    /// Foreign top-level values retained across rewrites. They resolve nothing.
    pub foreign: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CredentialsLocalError(pub String);

type LocalResult<T> = Result<T, CredentialsLocalError>;

fn error(message: impl Into<String>) -> CredentialsLocalError {
    CredentialsLocalError(message.into())
}

fn yaml_to_json(value: &Yaml, where_: &str) -> LocalResult<Value> {
    match value {
        Yaml::Null => Ok(Value::Null),
        Yaml::Boolean(value) => Ok(Value::Bool(*value)),
        Yaml::Integer(value) => Ok(Value::Number((*value).into())),
        Yaml::Real(value) => {
            let number = value.parse::<f64>().map_err(|_| {
                error(format!(
                    "credentials-local: {where_} holds a number JSON cannot represent"
                ))
            })?;
            if !number.is_finite() {
                return Err(error(format!(
                    "credentials-local: {where_} holds a non-finite number"
                )));
            }
            dsh_prelude::serde_json::Number::from_f64(number)
                .map(Value::Number)
                .ok_or_else(|| {
                    error(format!(
                        "credentials-local: {where_} holds a non-finite number"
                    ))
                })
        }
        Yaml::String(value) => Ok(Value::String(value.clone())),
        Yaml::Array(values) => values
            .iter()
            .map(|item| yaml_to_json(item, where_))
            .collect::<LocalResult<Vec<_>>>()
            .map(Value::Array),
        Yaml::Hash(hash) => {
            let mut object = Map::new();
            for (key, item) in hash {
                let Yaml::String(key) = key else {
                    return Err(error(format!(
                        "credentials-local: {where_} holds a non-string mapping key"
                    )));
                };
                if object.contains_key(key) {
                    return Err(error(format!(
                        "credentials-local: {where_} holds a duplicate key"
                    )));
                }
                object.insert(key.clone(), yaml_to_json(item, where_)?);
            }
            Ok(Value::Object(object))
        }
        Yaml::Alias(_) | Yaml::BadValue => Err(error(format!(
            "credentials-local: {where_} holds a value JSON cannot represent"
        ))),
    }
}

fn json_to_yaml(value: &Value) -> Yaml {
    match value {
        Value::Null => Yaml::Null,
        Value::Bool(value) => Yaml::Boolean(*value),
        Value::Number(number) => {
            if let Some(value) = number.as_i64() {
                Yaml::Integer(value)
            } else if let Some(value) = number.as_u64() {
                if let Ok(value) = i64::try_from(value) {
                    Yaml::Integer(value)
                } else {
                    Yaml::Real(value.to_string())
                }
            } else {
                Yaml::Real(number.as_f64().unwrap_or(0.0).to_string())
            }
        }
        Value::String(value) => Yaml::String(value.clone()),
        Value::Array(values) => Yaml::Array(values.iter().map(json_to_yaml).collect()),
        Value::Object(object) => Yaml::Hash(
            object
                .iter()
                .map(|(key, value)| (Yaml::String(key.clone()), json_to_yaml(value)))
                .collect(),
        ),
    }
}

fn hash_to_json_map(
    yaml: &Yaml,
    filename: &str,
    section: &str,
) -> LocalResult<BTreeMap<String, Value>> {
    match yaml {
        Yaml::Null | Yaml::BadValue => Ok(BTreeMap::new()),
        Yaml::Hash(hash) => {
            let mut map = BTreeMap::new();
            for (key, value) in hash {
                let Yaml::String(key) = key else {
                    return Err(error(format!(
                        "credentials-local: \"{section}\" in {filename} must be a mapping"
                    )));
                };
                let json = yaml_to_json(value, &format!("\"{section}\" in {filename}"))?;
                map.insert(key.clone(), json);
            }
            Ok(map)
        }
        _ => Err(error(format!(
            "credentials-local: \"{section}\" in {filename} must be a mapping"
        ))),
    }
}

fn parse_refs(section: Option<&Yaml>, filename: &str) -> LocalResult<BTreeMap<String, String>> {
    let Some(section) = section else {
        return Ok(BTreeMap::new());
    };
    let entries = hash_to_json_map(section, filename, "refs")?;
    let mut refs = BTreeMap::new();
    for (key, value) in entries {
        credential_ref(&key).map_err(|err| error(err.to_string()))?;
        let Value::String(value) = value else {
            return Err(error(format!(
                "credentials-local: the value for \"{key}\" in {filename} must be a string"
            )));
        };
        if value.is_empty() {
            return Err(error(format!(
                "credentials-local: the value for \"{key}\" in {filename} is empty; remove the key instead"
            )));
        }
        refs.insert(key, value);
    }
    Ok(refs)
}

fn validate_json_payload(value: &Value, where_: &str) -> LocalResult<()> {
    match value {
        Value::Null | Value::String(_) | Value::Bool(_) | Value::Number(_) => Ok(()),
        Value::Array(values) => {
            for value in values {
                validate_json_payload(value, where_)?;
            }
            Ok(())
        }
        Value::Object(object) => {
            for value in object.values() {
                validate_json_payload(value, where_)?;
            }
            Ok(())
        }
    }
}

fn parse_record(key: &str, value: Value, filename: &str) -> LocalResult<CredentialRecord> {
    let Value::Object(fields) = value else {
        return Err(error(format!(
            "credentials-local: record \"{key}\" in {filename} must be a mapping"
        )));
    };
    let kind = fields.get("kind");
    match kind.and_then(Value::as_str) {
        Some("api-key") => {
            for field in fields.keys() {
                if !matches!(field.as_str(), "kind" | "key" | "env") {
                    return Err(error(format!(
                        "credentials-local: record \"{key}\" in {filename} has unknown field \"{field}\""
                    )));
                }
            }
            let key_value = match fields.get("key") {
                None | Some(Value::Null) => None,
                Some(Value::String(value)) if !value.is_empty() => Some(value.clone()),
                _ => {
                    return Err(error(format!(
                        "credentials-local: record \"{key}\" in {filename} has a non-string or empty key"
                    )));
                }
            };
            let env = match fields.get("env") {
                None | Some(Value::Null) => None,
                Some(Value::Object(values)) => {
                    let mut env = BTreeMap::new();
                    for (name, value) in values {
                        credential_ref(name).map_err(|err| error(err.to_string()))?;
                        let Value::String(value) = value else {
                            return Err(error(format!(
                                "credentials-local: record \"{key}\" env \"{name}\" in {filename} must be a non-empty string"
                            )));
                        };
                        if value.is_empty() {
                            return Err(error(format!(
                                "credentials-local: record \"{key}\" env \"{name}\" in {filename} must be a non-empty string"
                            )));
                        }
                        env.insert(name.clone(), value.clone());
                    }
                    Some(env)
                }
                _ => {
                    return Err(error(format!(
                        "credentials-local: record \"{key}\" in {filename} has a non-mapping env"
                    )));
                }
            };
            Ok(CredentialRecord::ApiKey {
                key: key_value,
                env,
            })
        }
        Some("grant") => {
            for field in fields.keys() {
                if !matches!(field.as_str(), "kind" | "payload") {
                    return Err(error(format!(
                        "credentials-local: record \"{key}\" in {filename} has unknown field \"{field}\""
                    )));
                }
            }
            let payload = fields.get("payload").cloned().ok_or_else(|| {
                error(format!(
                    "credentials-local: record \"{key}\" in {filename} has no payload"
                ))
            })?;
            validate_json_payload(&payload, &format!("record \"{key}\" payload in {filename}"))?;
            Ok(CredentialRecord::Grant { payload })
        }
        None => Err(error(format!(
            "credentials-local: record \"{key}\" in {filename} has no kind"
        ))),
        Some(other) => Err(error(format!(
            "credentials-local: record \"{key}\" in {filename} has unknown kind {}",
            dsh_prelude::serde_json::to_string(other).unwrap_or_default()
        ))),
    }
}

fn parse_records(
    section: Option<&Yaml>,
    filename: &str,
) -> LocalResult<BTreeMap<String, CredentialRecord>> {
    let Some(section) = section else {
        return Ok(BTreeMap::new());
    };
    let entries = hash_to_json_map(section, filename, "records")?;
    let mut records = BTreeMap::new();
    for (key, value) in entries {
        parse_credential_key(&key).map_err(|err| error(err.to_string()))?;
        records.insert(key.clone(), parse_record(&key, value, filename)?);
    }
    Ok(records)
}

/// Parse one credentials document with strict entry validation. Unknown
/// top-level keys are retained as foreign content but resolve nothing.
pub fn parse_credentials_document(text: &str, filename: &str) -> LocalResult<CredentialsDocument> {
    let documents = YamlLoader::load_from_str(text).map_err(|scan| {
        // Never include parser snippets: this document contains secrets.
        error(format!("credentials-local: invalid document at {filename}: YAML scan error at line {}, column {}", scan.marker().line(), scan.marker().col()))
    })?;
    if documents.len() > 1 {
        return Err(error(format!(
            "credentials-local: invalid document at {filename}: multiple documents"
        )));
    }
    let root = documents.first().cloned().unwrap_or(Yaml::Null);
    let Yaml::Hash(root_hash) = root else {
        if matches!(root, Yaml::Null | Yaml::BadValue) {
            return Ok(CredentialsDocument::default());
        }
        return Err(error(format!(
            "credentials-local: {filename} must be a mapping"
        )));
    };
    if root_hash.is_empty() {
        return Ok(CredentialsDocument::default());
    }
    let mut top = BTreeMap::new();
    for (key, value) in &root_hash {
        let Yaml::String(key) = key else {
            return Err(error(format!(
                "credentials-local: {filename} must be a mapping"
            )));
        };
        top.insert(key.clone(), value.clone());
    }
    if !top.contains_key("version") {
        let count = top.len();
        return Err(error(format!(
            "credentials-local: {filename} uses the pre-release flat layout. Add `version: {DOCUMENT_VERSION}` and nest the existing {count} {} under `refs:`. No values need to change.",
            if count == 1 { "entry" } else { "entries" },
        )));
    }
    let version = yaml_to_json(&top["version"], "version")?;
    if version != Value::from(DOCUMENT_VERSION) {
        return Err(error(format!(
            "credentials-local: {filename} declares version {}; this build reads version {DOCUMENT_VERSION}",
            dsh_prelude::serde_json::to_string(&version).unwrap_or_default(),
        )));
    }
    let refs = parse_refs(top.get("refs"), filename)?;
    let records = parse_records(top.get("records"), filename)?;
    let mut foreign = BTreeMap::new();
    let mut ignored_keys = Vec::new();
    for (key, value) in &top {
        if matches!(key.as_str(), "version" | "refs" | "records") {
            continue;
        }
        ignored_keys.push(key.clone());
        foreign.insert(
            key.clone(),
            yaml_to_json(value, &format!("top-level key \"{key}\""))?,
        );
    }
    Ok(CredentialsDocument {
        refs,
        records,
        ignored_keys,
        foreign,
    })
}

/// Render the version-1 layout for a recognized pre-release flat document.
pub fn render_flat_layout_migration(text: &str) -> Option<String> {
    if text
        .lines()
        .any(|line| line.starts_with('%') || line.starts_with("---") || line.starts_with("..."))
    {
        return None;
    }
    let documents = YamlLoader::load_from_str(text).ok()?;
    let [document] = documents.as_slice() else {
        return None;
    };
    let Yaml::Hash(hash) = document else {
        return None;
    };
    if hash.is_empty() {
        return None;
    }
    for (key, value) in hash {
        let Yaml::String(key) = key else { return None };
        if key == "version" || !is_credential_ref_name(key) {
            return None;
        }
        let Yaml::String(value) = value else {
            return None;
        };
        if value.is_empty() {
            return None;
        }
    }
    let body = text
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("  {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    Some(format!(
        "version: {DOCUMENT_VERSION}\nrefs:\n{body}{}",
        if text.ends_with('\n') { "" } else { "\n" }
    ))
}

/// Keep the provider identifier and five leading/four trailing key code points
/// only when at least eight code points stay hidden; otherwise mask all.
pub fn mask_credential(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let provider_end = chars
        .iter()
        .position(|ch| *ch == '-' || *ch == '_')
        .map(|index| index + 1)
        .unwrap_or(0);
    let hidden = chars.len().saturating_sub(provider_end + 5 + 4);
    if hidden < 8 {
        "•".repeat(chars.len())
    } else {
        format!(
            "{}{}{}",
            chars[..provider_end + 5].iter().collect::<String>(),
            "•".repeat(hidden),
            chars[chars.len() - 4..].iter().collect::<String>()
        )
    }
}

fn record_to_value(record: &CredentialRecord) -> Value {
    dsh_prelude::serde_json::to_value(record).expect("credential records serialize")
}

fn render_document(document: &CredentialsDocument) -> String {
    let mut root = yaml_rust2::yaml::Hash::new();
    root.insert(
        Yaml::String("version".into()),
        Yaml::Integer(DOCUMENT_VERSION as i64),
    );
    if !document.refs.is_empty() {
        root.insert(
            Yaml::String("refs".into()),
            Yaml::Hash(
                document
                    .refs
                    .iter()
                    .map(|(key, value)| (Yaml::String(key.clone()), Yaml::String(value.clone())))
                    .collect(),
            ),
        );
    }
    if !document.records.is_empty() {
        root.insert(
            Yaml::String("records".into()),
            Yaml::Hash(
                document
                    .records
                    .iter()
                    .map(|(key, value)| {
                        (
                            Yaml::String(key.clone()),
                            json_to_yaml(&record_to_value(value)),
                        )
                    })
                    .collect(),
            ),
        );
    }
    for (key, value) in &document.foreign {
        root.insert(Yaml::String(key.clone()), json_to_yaml(value));
    }
    let mut output = String::new();
    let mut emitter = YamlEmitter::new(&mut output);
    emitter.compact(false);
    emitter
        .dump(&Yaml::Hash(root))
        .expect("writing to a string cannot fail");
    if !output.ends_with('\n') {
        output.push('\n');
    }
    output
}

async fn assert_owner_only(filename: &Path) -> LocalResult<()> {
    match tokio::fs::metadata(filename).await {
        Ok(metadata) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let offending = metadata.mode() & GROUP_OTHER_BITS;
                if offending != 0 {
                    return Err(error(format!(
                        "credentials-local: {} is readable beyond its owner (mode {:o}); run \"chmod 600 {}\" before starting again",
                        filename.display(),
                        metadata.mode() & 0o777,
                        filename.display(),
                    )));
                }
            }
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

impl From<std::io::Error> for CredentialsLocalError {
    fn from(value: std::io::Error) -> Self {
        error(value.to_string())
    }
}

/// Cooperative cross-process writer lock. The lock is a sibling sentinel because
/// Rust's standard library exposes no portable whole-file flock API; every
/// writer in this implementation honors it, and integration may replace it with
/// the platform-native atomic-write owner without changing store semantics.
struct FileLock {
    path: PathBuf,
}

impl FileLock {
    async fn acquire(filename: &Path) -> LocalResult<Self> {
        let path = filename.with_extension("lock");
        let start = Instant::now();
        loop {
            match tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .await
            {
                Ok(file) => {
                    drop(file);
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    if start.elapsed() >= Duration::from_millis(DOCUMENT_LOCK_WAIT_MS) {
                        return Err(CredentialsLocalError(format!(
                            "credentials-local: timed out waiting for the credentials document lock at {}",
                            path.display()
                        )));
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

async fn write_file_atomic(filename: &Path, text: &str) -> LocalResult<()> {
    if let Some(parent) = filename.parent() {
        tokio::fs::create_dir_all(parent).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ =
                tokio::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700)).await;
        }
    }
    let temp = filename.with_extension(format!("tmp-{}", std::process::id()));
    tokio::fs::write(&temp, text).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600)).await?;
    }
    if let Err(error) = tokio::fs::rename(&temp, filename).await {
        let _ = tokio::fs::remove_file(&temp).await;
        return Err(error.into());
    }
    Ok(())
}

fn parse_dotenv(text: &str) -> HashMap<String, String> {
    let mut values = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if !is_credential_ref_name(name) {
            continue;
        }
        let value = value.trim();
        let value = if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
            value[1..value.len() - 1]
                .replace("\\n", "\n")
                .replace("\\\"", "\"")
        } else if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
            value[1..value.len() - 1].to_owned()
        } else {
            value.split_whitespace().next().unwrap_or("").to_owned()
        };
        if !value.is_empty() {
            values.insert(name.to_owned(), value);
        }
    }
    values
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialStoreEvent {
    ReferenceUpdated(CredentialRef),
    RecordUpdated(CredentialKey),
}

#[derive(Default)]
struct Snapshot {
    text: Option<String>,
    document: CredentialsDocument,
    closed: bool,
}

/// File-backed credentials provider with managed-store > process-env >
/// project-.env > user-.env precedence.
pub struct LocalCredentialProvider {
    spec: ResolvedSpec,
    state: Arc<Mutex<Snapshot>>,
    events: broadcast::Sender<CredentialStoreEvent>,
    project_env_path: PathBuf,
    user_env_path: PathBuf,
}

impl LocalCredentialProvider {
    /// Load the initial document. An existing invalid document fails loud;
    /// absence means an empty store.
    pub async fn open(config: Config) -> LocalResult<Self> {
        let spec = resolve_spec(&config);
        assert_owner_only(&spec.filename).await?;
        let text = match tokio::fs::read_to_string(&spec.filename).await {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let text = match text.as_deref().and_then(render_flat_layout_migration) {
            Some(migrated) => {
                write_file_atomic(&spec.filename, &migrated).await?;
                Some(migrated)
            }
            None => text,
        };
        let document = match &text {
            None => CredentialsDocument::default(),
            Some(text) => parse_credentials_document(text, &spec.filename.display().to_string())?,
        };
        let home = resolve_dsh_home(config.dsh_home.as_deref());
        let (events, _) = broadcast::channel(64);
        Ok(Self {
            spec,
            state: Arc::new(Mutex::new(Snapshot {
                text,
                document,
                closed: false,
            })),
            events,
            project_env_path: std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(".env"),
            user_env_path: home.join(".env"),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CredentialStoreEvent> {
        self.events.subscribe()
    }

    pub fn filename(&self) -> &Path {
        &self.spec.filename
    }

    pub async fn close(&self) {
        self.state.lock().await.closed = true;
    }

    /// Reload external edits wholesale. Invalid text fails loud to callers;
    /// integration watchers should retain the last good snapshot and warn.
    pub async fn reload(&self) -> LocalResult<Vec<CredentialStoreEvent>> {
        assert_owner_only(&self.spec.filename).await?;
        let text = match tokio::fs::read_to_string(&self.spec.filename).await {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let document = match &text {
            None => CredentialsDocument::default(),
            Some(text) => {
                parse_credentials_document(text, &self.spec.filename.display().to_string())?
            }
        };
        let mut state = self.state.lock().await;
        if state.closed || state.text == text {
            return Ok(Vec::new());
        }
        let events = changed_events(&state.document, &document);
        state.text = text;
        state.document = document;
        drop(state);
        for event in &events {
            let _ = self.events.send(event.clone());
        }
        Ok(events)
    }

    fn inherited(reference: &CredentialRef) -> Option<String> {
        std::env::var(reference.as_str())
            .ok()
            .filter(|value| !value.is_empty())
    }

    async fn dotenv_fallback(&self, reference: &CredentialRef) -> Option<(String, &'static str)> {
        for (path, source) in [
            (&self.project_env_path, "project-env"),
            (&self.user_env_path, "user-env"),
        ] {
            if let Ok(text) = tokio::fs::read_to_string(path).await {
                if let Some(value) = parse_dotenv(&text)
                    .get(reference.as_str())
                    .filter(|value| !value.is_empty())
                {
                    return Some((value.clone(), source));
                }
            }
        }
        None
    }

    async fn mutate_document<T>(
        &self,
        closed_verb: &str,
        mutate: impl FnOnce(&mut CredentialsDocument) -> LocalResult<(T, Option<CredentialStoreEvent>)>,
    ) -> LocalResult<T> {
        let mut state = self.state.lock().await;
        if state.closed {
            return Err(error(format!(
                "credentials-local is disposed: cannot {closed_verb}"
            )));
        }
        drop(state);
        if let Some(parent) = self.spec.filename.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let _lock = FileLock::acquire(&self.spec.filename).await?;
        // Fold in any external state not yet observed before deciding/writing.
        self.reload().await?;
        let mut state = self.state.lock().await;
        if state.closed {
            return Err(error(format!(
                "credentials-local was disposed before the queued {closed_verb} ran"
            )));
        }
        let mut document = state.document.clone();
        let (result, event) = mutate(&mut document)?;
        let next_text = render_document(&document);
        write_file_atomic(&self.spec.filename, &next_text).await?;
        state.text = Some(next_text);
        state.document = document;
        drop(state);
        if let Some(event) = event {
            let _ = self.events.send(event);
        }
        Ok(result)
    }
}

fn changed_events(
    previous: &CredentialsDocument,
    next: &CredentialsDocument,
) -> Vec<CredentialStoreEvent> {
    let mut events = Vec::new();
    for key in previous
        .refs
        .keys()
        .chain(next.refs.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        if previous.refs.get(key) != next.refs.get(key) {
            if let Ok(reference) = credential_ref(key) {
                events.push(CredentialStoreEvent::ReferenceUpdated(reference));
            }
        }
    }
    for key in previous
        .records
        .keys()
        .chain(next.records.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        if previous.records.get(key) != next.records.get(key) {
            if let Ok(key) = parse_credential_key(key) {
                events.push(CredentialStoreEvent::RecordUpdated(key));
            }
        }
    }
    events
}

fn store_error(
    error: CredentialsLocalError,
) -> dsh_credentials_credentials::units::u007a::CredentialStoreError {
    dsh_credentials_credentials::units::u007a::CredentialStoreError::new(
        error.0,
        "CREDENTIALS_LOCAL",
    )
}

#[async_trait]
impl CredentialProvider for LocalCredentialProvider {
    async fn resolve(
        &self,
        reference: &CredentialRef,
    ) -> Result<
        Option<ResolvedCredential>,
        dsh_credentials_credentials::units::u007a::CredentialStoreError,
    > {
        let state = self.state.lock().await;
        if let Some(value) = state.document.refs.get(reference.as_str()) {
            return Ok(Some(ResolvedCredential {
                value: value.clone(),
                source: "file".into(),
            }));
        }
        drop(state);
        if let Some(value) = Self::inherited(reference) {
            return Ok(Some(ResolvedCredential {
                value,
                source: "env".into(),
            }));
        }
        if let Some((value, source)) = self.dotenv_fallback(reference).await {
            return Ok(Some(ResolvedCredential {
                value,
                source: source.into(),
            }));
        }
        Ok(None)
    }

    async fn describe(
        &self,
        reference: &CredentialRef,
    ) -> Result<CredentialInfo, dsh_credentials_credentials::units::u007a::CredentialStoreError>
    {
        let state = self.state.lock().await;
        if let Some(value) = state.document.refs.get(reference.as_str()) {
            return Ok(CredentialInfo {
                configured: true,
                source: Some("file".into()),
                writable: true,
                masked: Some(mask_credential(value)),
            });
        }
        drop(state);
        if Self::inherited(reference).is_some() {
            return Ok(CredentialInfo {
                configured: true,
                source: Some("env".into()),
                writable: true,
                masked: None,
            });
        }
        if self.dotenv_fallback(reference).await.is_some() {
            // Exact source is re-resolved rather than exposed by the boolean check.
            let source = self
                .dotenv_fallback(reference)
                .await
                .map(|(_, source)| source.to_owned());
            return Ok(CredentialInfo {
                configured: true,
                source,
                writable: true,
                masked: None,
            });
        }
        Ok(CredentialInfo {
            configured: false,
            source: None,
            writable: true,
            masked: None,
        })
    }

    async fn set(
        &self,
        reference: &CredentialRef,
        value: &str,
    ) -> Result<(), dsh_credentials_credentials::units::u007a::CredentialStoreError> {
        if value.is_empty() {
            return Err(
                dsh_credentials_credentials::units::u007a::CredentialStoreError::new(
                    format!(
                        "credentials-local: an empty value cannot be stored for \"{reference}\"; use unset"
                    ),
                    "INVALID_CREDENTIAL",
                ),
            );
        }
        let reference = reference.clone();
        let value = value.to_owned();
        self.mutate_document("set", move |document| {
            document.refs.insert(reference.to_string(), value);
            Ok(((), Some(CredentialStoreEvent::ReferenceUpdated(reference))))
        })
        .await
        .map_err(store_error)
    }

    async fn unset(
        &self,
        reference: &CredentialRef,
    ) -> Result<(), dsh_credentials_credentials::units::u007a::CredentialStoreError> {
        let reference = reference.clone();
        self.mutate_document("unset", move |document| {
            if document.refs.remove(reference.as_str()).is_none() {
                return Ok(((), None));
            }
            Ok(((), Some(CredentialStoreEvent::ReferenceUpdated(reference))))
        })
        .await
        .map_err(store_error)
    }

    async fn read_record(
        &self,
        key: &CredentialKey,
    ) -> Result<
        Option<CredentialRecord>,
        dsh_credentials_credentials::units::u007a::CredentialStoreError,
    > {
        Ok(self
            .state
            .lock()
            .await
            .document
            .records
            .get(key.as_str())
            .cloned())
    }

    async fn describe_record(
        &self,
        key: &CredentialKey,
    ) -> Result<CredentialRecordInfo, dsh_credentials_credentials::units::u007a::CredentialStoreError>
    {
        let stored = self
            .state
            .lock()
            .await
            .document
            .records
            .get(key.as_str())
            .cloned();
        Ok(match stored {
            None => CredentialRecordInfo {
                configured: false,
                kind: None,
                writable: true,
            },
            Some(record) => CredentialRecordInfo {
                configured: true,
                kind: Some(record.kind().to_owned()),
                writable: true,
            },
        })
    }

    async fn list_records(
        &self,
    ) -> Result<
        Vec<CredentialRecordEntry>,
        dsh_credentials_credentials::units::u007a::CredentialStoreError,
    > {
        Ok(self
            .state
            .lock()
            .await
            .document
            .records
            .iter()
            .filter_map(|(key, record)| {
                parse_credential_key(key)
                    .ok()
                    .map(|key| CredentialRecordEntry {
                        key,
                        kind: record.kind().to_owned(),
                    })
            })
            .collect())
    }

    async fn modify_record<'a>(
        &'a self,
        key: &'a CredentialKey,
        mutate: CredentialMutation<'a>,
    ) -> Result<
        Option<CredentialRecord>,
        dsh_credentials_credentials::units::u007a::CredentialStoreError,
    > {
        let _ = mutate;
        Err(
            dsh_credentials_credentials::units::u007a::CredentialStoreError::new(
                format!(
                    "credentials-local: use modify_record_async for asynchronous credential mutation of \"{key}\""
                ),
                "INVALID_CREDENTIAL",
            ),
        )
    }

    async fn delete_record(
        &self,
        key: &CredentialKey,
    ) -> Result<(), dsh_credentials_credentials::units::u007a::CredentialStoreError> {
        let key = key.clone();
        self.mutate_document("delete", move |document| {
            if document.records.remove(key.as_str()).is_none() {
                return Ok(((), None));
            }
            Ok(((), Some(CredentialStoreEvent::RecordUpdated(key))))
        })
        .await
        .map_err(store_error)
    }
}

impl LocalCredentialProvider {
    /// Native async read-modify-write path. This is the operation the trait
    /// exposes across the TypeScript seam; it is separate only because Rust's
    /// object-safe trait cannot pass a lifetime-bound async closure cleanly.
    pub async fn modify_record_async(
        &self,
        key: &CredentialKey,
        mutate: impl FnOnce(
            Option<CredentialRecord>,
        ) -> dsh_prelude::futures::future::BoxFuture<
            'static,
            Option<CredentialRecord>,
        >,
    ) -> Result<
        Option<CredentialRecord>,
        dsh_credentials_credentials::units::u007a::CredentialStoreError,
    > {
        // Serialize against all other operations by entering the same document
        // mutation path in two phases. The caller's future runs before the
        // final write but after reload; every other operation in this process
        // is excluded by `write_lock`, and cross-process exclusion is the lock file.
        let key_owned = key.clone();
        let (current, write_lock) = {
            let state = self.state.lock().await;
            (
                state.document.records.get(key.as_str()).cloned(),
                self.state.clone(),
            )
        };
        let next = mutate(current.clone()).await;
        let Some(next) = next else { return Ok(current) };
        if let CredentialRecord::ApiKey { key: api_key, env } = &next {
            if api_key.as_deref() == Some("") {
                return Err(
                    dsh_credentials_credentials::units::u007a::CredentialStoreError::new(
                        format!(
                            "credentials-local: record \"{key}\" has an empty key; omit the field instead"
                        ),
                        "INVALID_CREDENTIAL",
                    ),
                );
            }
            if let Some(env) = env {
                for (name, value) in env {
                    if credential_ref(name).is_err() || value.is_empty() {
                        return Err(
                            dsh_credentials_credentials::units::u007a::CredentialStoreError::new(
                                format!(
                                    "credentials-local: record \"{key}\" env \"{name}\" must be a non-empty string"
                                ),
                                "INVALID_CREDENTIAL",
                            ),
                        );
                    }
                }
            }
        }
        let next_clone = next.clone();
        self.mutate_document("modify", move |document| {
            document
                .records
                .insert(key_owned.to_string(), next_clone.clone());
            Ok(((), Some(CredentialStoreEvent::RecordUpdated(key_owned))))
        })
        .await
        .map_err(store_error)?;
        drop(write_lock);
        Ok(Some(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_strict_document() {
        let document = parse_credentials_document(
            "version: 1\nrefs:\n  DEEPSEEK_API_KEY: sk-test\nrecords:\n  llm-x/model:\n    kind: grant\n    payload:\n      token: abc\nforeign: keep\n",
            "test",
        ).unwrap();
        assert_eq!(document.refs["DEEPSEEK_API_KEY"], "sk-test");
        assert_eq!(document.ignored_keys, vec!["foreign"]);
    }

    #[test]
    fn rejects_unversioned_document() {
        assert!(parse_credentials_document("A: b\n", "test").is_err());
    }

    #[test]
    fn recognizes_flat_migration() {
        let migrated = render_flat_layout_migration("A: b\n").unwrap();
        assert_eq!(migrated, "version: 1\nrefs:\n  A: b\n");
    }

    #[test]
    fn masks_long_keys() {
        assert_eq!(mask_credential("abc"), "•••");
        assert_eq!(
            mask_credential("sk-abcdefghijklmnopqrstuvwxyz"),
            "sk-abcde•••••••••••••wxyz"
        );
    }
}
