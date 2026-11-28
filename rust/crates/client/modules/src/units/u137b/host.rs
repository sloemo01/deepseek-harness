//! Host-side client module registry, bundle composition, combo responses, and asset route.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use url::Url;

use crate::units::u137c::{
    WebBootBatch, WebBootBatchPhase, WebBootEntry, WebBootGraph, WebBootRelease,
    exact_package_specifier, parse_dsh_client, strip_client_suffix,
};

use super::assets::{PACKAGE_ASSET_SEGMENT, package_asset_media_type};
use super::config_sync::{Principal, SyncedConfigPublisher};

pub const CLIENT_BUNDLE_BUILD_INSTRUCTION: &str = "run `pnpm run build` before launch";
pub const IMMUTABLE_CACHE: &str = "public, max-age=31536000, immutable";
pub const MAX_COMBO_URL_BYTES: usize = 3 * 1024;
pub const HASH_REVISION_LENGTH: usize = 12;
pub const COMBO_REVISION_PLACEHOLDER: &str = "000000000000";
pub const PLUGIN_ROUTE: &str = "/plugins";
pub const CLIENT_MODULES_ID: &str = "@deepseek-ai/dsh-client-modules";

/// Host release identity for one package version, with the same commit
/// environment contract as the TypeScript host artifact.
pub fn release_for_version(version: impl Into<String>) -> WebBootRelease {
    WebBootRelease {
        version: version.into(),
        commit: std::env::var("DSH_CLIENT_COMMIT_HASH").ok(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebBootRowFields {
    pub inject: Option<Vec<String>>,
    pub external: Vec<String>,
    pub immediately: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClientArtifactBaseline {
    pub path: String,
    pub mtime_ms: f64,
    pub ctime_ms: f64,
    pub size: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PkgMeta {
    pub client_path: String,
    pub manifest_path: String,
    pub inject: Option<Vec<String>>,
    pub external: Vec<String>,
    pub immediately: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedPkgMeta {
    pub package_name: String,
    pub meta: PkgMeta,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClientPackageSource {
    pub package_name: String,
    pub meta: PkgMeta,
    pub loader_name: String,
    pub base_url: String,
    pub source_key: String,
}

#[derive(Clone, Debug)]
pub struct MissingClientBundleError {
    pub package_name: String,
    pub client_path: String,
    pub cause: String,
}

impl std::fmt::Display for MissingClientBundleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "client-modules: client bundle not found; {CLIENT_BUNDLE_BUILD_INSTRUCTION}:\n  package: {}\n  path: {}",
            self.package_name, self.client_path
        )
    }
}

impl std::error::Error for MissingClientBundleError {}

#[derive(Clone, Debug)]
pub struct ClientPackageCompositionError {
    pub failures: Vec<String>,
}

impl std::fmt::Display for ClientPackageCompositionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let package_noun = if self.failures.len() == 1 {
            "package"
        } else {
            "packages"
        };
        write!(
            f,
            "client-modules: {} client {} failed to compose:",
            self.failures.len(),
            package_noun
        )?;
        for failure in &self.failures {
            write!(f, "\n    - {failure}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ClientPackageCompositionError {}

#[derive(Clone)]
pub struct WebPluginRecord {
    pub entry: WebBootEntry,
    pub loader_name: String,
    pub source_key: String,
    pub meta: PkgMeta,
    pub bundle: Arc<Vec<u8>>,
    pub baseline: ClientArtifactBaseline,
}

#[derive(Clone)]
pub struct ComboResource {
    pub id: String,
    pub rev: String,
    pub client_path: String,
    pub file_name: String,
    pub bundle: Arc<Vec<u8>>,
}

type BodyProducer = Arc<dyn Fn() -> Result<Vec<u8>, String> + Send + Sync>;

/// One lazily materialized immutable response body. Successful bodies are cached;
/// failures are not cached, so the next request produces again.
#[derive(Clone)]
pub struct LazyBody {
    producer: BodyProducer,
    cached: Arc<Mutex<Option<Vec<u8>>>>,
}

impl LazyBody {
    pub fn new(producer: BodyProducer) -> Self {
        Self {
            producer,
            cached: Arc::new(Mutex::new(None)),
        }
    }

    pub fn body(&self) -> Result<Vec<u8>, String> {
        if let Some(body) = self.cached.lock().expect("lazy body poisoned").as_ref() {
            return Ok(body.clone());
        }
        let body = (self.producer)()?;
        *self.cached.lock().expect("lazy body poisoned") = Some(body.clone());
        Ok(body)
    }
}

#[derive(Clone)]
pub struct LazyResponse {
    pub content_type: String,
    pub body: LazyBody,
}

#[derive(Clone)]
pub struct ComboArtifact {
    pub url: String,
    pub rev: String,
    pub entries: Vec<String>,
    pub source_map_url: String,
    pub script_body: LazyBody,
    pub source_map_body: LazyBody,
}

#[derive(Clone)]
pub struct BatchArtifact {
    pub artifact: ComboArtifact,
    pub descriptor: WebBootBatch,
}

fn client_export_of(
    pkg_name: &str,
    exports_field: Option<&Value>,
) -> Result<Option<String>, String> {
    let Some(exports_field) = exports_field else {
        return Ok(None);
    };
    let Some(client) = exports_field
        .as_object()
        .and_then(|exports| exports.get("./client"))
    else {
        return Ok(None);
    };
    if let Some(client) = client.as_str() {
        return Ok(Some(client.to_owned()));
    }
    if let Some(object) = client.as_object() {
        if let Some(fallback) = object.get("default").and_then(Value::as_str) {
            return Ok(Some(fallback.to_owned()));
        }
    }
    Err(format!(
        "client-modules: {pkg_name} exports[\"./client\"] must be a string or an object with a string default"
    ))
}

/// sha1 metadata hash shortened to 12 hex chars.
pub fn short_hash(input: &str) -> String {
    let mut hash = Sha1::new();
    hash.update(input.as_bytes());
    format!("{:x}", hash.finalize())[..HASH_REVISION_LENGTH].to_owned()
}

/// Hash response fields without allowing bytes to move across field boundaries.
pub fn framed_hash(domain: &str, parts: &[&str]) -> String {
    let mut hash = Sha1::new();
    hash.update(domain.as_bytes());
    hash.update(b"\0");
    for part in parts {
        hash.update(format!("{}:", part.len()).as_bytes());
        hash.update(part.as_bytes());
    }
    format!("{:x}", hash.finalize())[..HASH_REVISION_LENGTH].to_owned()
}

/// Identify an entry's build from filesystem metadata without hashing contents.
pub fn artifact_revision(baseline: &ClientArtifactBaseline) -> String {
    framed_hash(
        "plugin-artifact",
        &[
            &baseline.mtime_ms.to_string(),
            &baseline.ctime_ms.to_string(),
            &baseline.size.to_string(),
        ],
    )
}

pub fn combo_search(ids: &[String], rev: &str, source_map: bool) -> String {
    let resources = ids
        .iter()
        .map(|id| format!("{id}/client.js{}", if source_map { ".map" } else { "" }))
        .collect::<Vec<_>>()
        .join(",");
    format!("??{resources}&rev={rev}")
}

pub fn combo_url(ids: &[String], rev: &str, source_map: bool) -> String {
    format!("{PLUGIN_ROUTE}/{}", combo_search(ids, rev, source_map))
}

pub fn combo_reference(ids: &[String], rev: &str, source_map: bool) -> String {
    combo_url(ids, rev, source_map)[1..].to_owned()
}

pub fn chunk_url_host(id: &str, file_name: &str, rev: &str, source_map: bool) -> String {
    format!(
        "{PLUGIN_ROUTE}/{id}/{file_name}{}?rev={rev}",
        if source_map { ".map" } else { "" }
    )
}

pub fn chunk_map_reference(file_name: &str, rev: &str) -> String {
    format!("{file_name}.map?rev={rev}")
}

fn projected_combo_url_bytes(records: &[WebPluginRecord]) -> usize {
    combo_reference(
        &records
            .iter()
            .map(|record| record.entry.id.clone())
            .collect::<Vec<_>>(),
        COMBO_REVISION_PLACEHOLDER,
        true,
    )
    .len()
}

/// Partition one phase in graph order without allowing a generated URL above the limit.
pub fn partition_combo_records(
    records: &[WebPluginRecord],
) -> Result<Vec<Vec<WebPluginRecord>>, String> {
    let mut chunks = Vec::<Vec<WebPluginRecord>>::new();
    let mut current = Vec::<WebPluginRecord>::new();
    for record in records {
        let mut candidate = current.clone();
        candidate.push(record.clone());
        if projected_combo_url_bytes(&candidate) <= MAX_COMBO_URL_BYTES {
            current = candidate;
            continue;
        }
        if current.is_empty() {
            return Err(format!(
                "client-modules: {} exceeds the {MAX_COMBO_URL_BYTES}-byte combo URL limit",
                record.entry.id
            ));
        }
        chunks.push(current);
        current = vec![record.clone()];
        if projected_combo_url_bytes(&current) > MAX_COMBO_URL_BYTES {
            return Err(format!(
                "client-modules: {} exceeds the {MAX_COMBO_URL_BYTES}-byte combo URL limit",
                record.entry.id
            ));
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    Ok(chunks)
}

pub struct PreparedSource {
    pub source: String,
    pub fallback_source: String,
}

fn strip_trailing_directive(source: &str, directive: &str) -> (String, Option<String>) {
    let trimmed_end = source.strip_suffix('\n').unwrap_or(source);
    let line_start = trimmed_end.rfind('\n').map_or(0, |index| index + 1);
    let line = &trimmed_end[line_start..];
    if let Some(value) = line.strip_prefix(directive) {
        let mut retained = trimmed_end[..line_start].to_owned();
        if source.len() == trimmed_end.len() && !retained.is_empty() && !retained.ends_with('\n') {
            retained.push('\n');
        }
        return (retained, Some(value.to_owned()));
    }
    (source.to_owned(), None)
}

/// Remove bundle-local debug directives and retain their stable generated-file name.
pub fn prepare_source(resource: &ComboResource) -> PreparedSource {
    let original = String::from_utf8_lossy(&resource.bundle).into_owned();
    let (without_url, source_url) = strip_trailing_directive(&original, "//# sourceURL=");
    let (mut source, _) = strip_trailing_directive(&without_url, "//# sourceMappingURL=");
    if !source.ends_with('\n') {
        source.push('\n');
    }
    let fallback_source = match source_url {
        None => format!("/plugins/{}/{}", resource.id, resource.file_name),
        Some(url)
            if url.starts_with('/') || {
                let mut chars = url.chars();
                chars
                    .next()
                    .is_some_and(|first| first.is_ascii_alphabetic())
                    && url
                        .chars()
                        .take_while(|ch| *ch != ':')
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-'))
                    && url.contains(':')
            } =>
        {
            url
        }
        Some(url) => format!("/{url}"),
    };
    PreparedSource {
        source,
        fallback_source,
    }
}

pub fn combo_script(input: &str, source_map_url: Option<&str>) -> Vec<u8> {
    match source_map_url {
        None => input.as_bytes().to_vec(),
        Some(url) => format!("{input}//# sourceMappingURL={url}\n").into_bytes(),
    }
}

/// Read and parse an optional source map.
pub fn read_source_map(
    client_path: &str,
) -> Result<Option<serde_json::Map<String, Value>>, String> {
    let path = format!("{client_path}.map");
    let body = match fs::read(&path) {
        Ok(body) => body,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let value: Value = serde_json::from_slice(&body).map_err(|error| {
        format!("client-modules: {path} is not a regular Source Map v3 object: {error}")
    })?;
    let Some(parsed) = value.as_object() else {
        return Err(format!(
            "client-modules: {path} is not a regular Source Map v3 object"
        ));
    };
    let valid = parsed.get("version").and_then(Value::as_u64) == Some(3)
        && parsed
            .get("sources")
            .and_then(Value::as_array)
            .is_some_and(|sources| sources.iter().all(Value::is_string))
        && parsed
            .get("names")
            .and_then(Value::as_array)
            .is_some_and(|names| names.iter().all(Value::is_string))
        && parsed.get("mappings").is_some_and(Value::is_string);
    if !valid {
        return Err(format!(
            "client-modules: {path} is not a regular Source Map v3 object"
        ));
    }
    Ok(Some(parsed.clone()))
}

fn newline_count(value: &str) -> usize {
    value.chars().filter(|ch| *ch == '\n').count()
}

fn combo_section_map(
    resource: &ComboResource,
    original: &serde_json::Map<String, Value>,
) -> Result<serde_json::Map<String, Value>, String> {
    let base = Url::parse(&format!(
        "http://dsh.invalid/plugins/{}/client.js.map",
        resource.id
    ))
    .map_err(|error| error.to_string())?;
    let source_root = original
        .get("sourceRoot")
        .and_then(Value::as_str)
        .unwrap_or("");
    let sources = original
        .get("sources")
        .and_then(Value::as_array)
        .ok_or_else(|| "client-modules: malformed source map sources".to_owned())?;
    let mut relocated = Vec::new();
    for source in sources {
        let source = source
            .as_str()
            .ok_or_else(|| "client-modules: malformed source map source".to_owned())?;
        let separator =
            if !source_root.is_empty() && !source_root.ends_with('/') && !source.starts_with('/') {
                "/"
            } else {
                ""
            };
        let resolved = base
            .join(&format!("{source_root}{separator}{source}"))
            .map_err(|error| error.to_string())?;
        relocated.push(if resolved.origin() == base.origin() {
            let mut value = resolved.path().to_owned();
            if let Some(query) = resolved.query() {
                value.push('?');
                value.push_str(query);
            }
            if let Some(fragment) = resolved.fragment() {
                value.push('#');
                value.push_str(fragment);
            }
            value
        } else {
            resolved.to_string()
        });
    }
    let mut section = original.clone();
    section.insert(
        "sources".to_owned(),
        Value::Array(relocated.into_iter().map(Value::String).collect()),
    );
    section.remove("sourceRoot");
    Ok(section)
}

fn identity_section_map(source: &str, source_url: &str) -> serde_json::Map<String, Value> {
    let mappings = (0..newline_count(source))
        .map(|index| if index == 0 { "AAAA" } else { "AACA" })
        .collect::<Vec<_>>()
        .join(";");
    [
        ("version".to_owned(), Value::from(3)),
        ("names".to_owned(), Value::Array(Vec::new())),
        ("sources".to_owned(), serde_json::json!([source_url])),
        ("sourcesContent".to_owned(), serde_json::json!([source])),
        ("mappings".to_owned(), Value::String(mappings)),
    ]
    .into_iter()
    .collect()
}

pub fn combo_revision(resources: &[ComboResource]) -> String {
    let parts = resources
        .iter()
        .flat_map(|resource| [resource.id.as_str(), resource.rev.as_str()])
        .collect::<Vec<_>>();
    framed_hash("combo", &parts)
}

pub fn build_combo_script(resources: &[ComboResource], source_map_url: &str) -> Vec<u8> {
    let mut source = String::new();
    for resource in resources {
        source.push_str(&prepare_source(resource).source);
        source.push_str(";\n");
    }
    combo_script(&source, Some(source_map_url))
}

fn read_source_map_lenient(client_path: &str) -> Option<serde_json::Map<String, Value>> {
    match read_source_map(client_path) {
        Ok(map) => map,
        Err(error) => {
            dsh_prelude::tracing::warn!("{error}");
            None
        }
    }
}

/// Compose one indexed map from source-map files read for this request.
pub fn build_combo_source_map(
    resources: &[ComboResource],
    file_name: &str,
) -> Result<Vec<u8>, String> {
    let mut sections = Vec::new();
    let mut line = 0usize;
    for resource in resources {
        let prepared = prepare_source(resource);
        let source_map = read_source_map_lenient(&resource.client_path);
        let mut section = identity_section_map(&prepared.source, &prepared.fallback_source);
        if let Some(source_map) = source_map {
            if let Ok(rewritten) = combo_section_map(resource, &source_map) {
                section = rewritten;
            }
        }
        sections.push(serde_json::json!({
            "offset": { "line": line, "column": 0 },
            "map": section,
        }));
        line += newline_count(&format!("{};\n", prepared.source));
    }
    Ok(format!(
        "{}\n",
        serde_json::json!({
            "version": 3,
            "file": file_name,
            "sections": sections,
        })
    )
    .into_bytes())
}

fn resources_of(records: &[WebPluginRecord]) -> Vec<ComboResource> {
    records
        .iter()
        .map(|record| ComboResource {
            id: record.entry.id.clone(),
            rev: record.entry.rev.clone(),
            client_path: record.meta.client_path.clone(),
            file_name: "client.js".to_owned(),
            bundle: Arc::clone(&record.bundle),
        })
        .collect()
}

pub fn build_combo(records: &[WebPluginRecord], revision: Option<String>) -> ComboArtifact {
    let resources = resources_of(records);
    let rev = revision.unwrap_or_else(|| combo_revision(&resources));
    let entries = resources
        .iter()
        .map(|resource| resource.id.clone())
        .collect::<Vec<_>>();
    let url = combo_url(&entries, &rev, false);
    let source_map_url = combo_url(&entries, &rev, true);
    let script_resources = resources.clone();
    let script_entries = entries.clone();
    let script_rev = rev.clone();
    let map_resources = resources;
    ComboArtifact {
        url,
        rev: rev.clone(),
        entries,
        source_map_url,
        script_body: LazyBody::new(Arc::new(move || {
            build_combo_script_script(
                &script_resources,
                &combo_search(&script_entries, &script_rev, true),
            )
        })),
        source_map_body: LazyBody::new(Arc::new(move || {
            build_combo_source_map(&map_resources, "client.js")
        })),
    }
}

fn build_combo_script_script(
    resources: &[ComboResource],
    source_map_url: &str,
) -> Result<Vec<u8>, String> {
    Ok(build_combo_script(resources, source_map_url))
}

pub fn build_batch(phase: WebBootBatchPhase, records: &[WebPluginRecord]) -> BatchArtifact {
    let artifact = build_combo(records, None);
    BatchArtifact {
        descriptor: WebBootBatch {
            phase,
            url: artifact.url[1..].to_owned(),
            rev: artifact.rev.clone(),
            entries: artifact.entries.clone(),
        },
        artifact,
    }
}

pub fn graph_row(id: &str, rev: &str, fields: &WebBootRowFields) -> WebBootEntry {
    WebBootEntry {
        id: id.to_owned(),
        url: combo_reference(&[id.to_owned()], rev, false),
        rev: rev.to_owned(),
        inject: fields.inject.clone(),
        immediately: fields.immediately.then_some(true),
        external: (!fields.external.is_empty()).then(|| fields.external.clone()),
        config: None,
    }
}

/// Order rows so every requested dynamic package precedes its consumers.
pub fn order_by_module_graph(entries: &[WebBootEntry]) -> Result<Vec<WebBootEntry>, String> {
    let rows_by_id = entries
        .iter()
        .cloned()
        .map(|entry| (entry.id.clone(), entry))
        .collect::<BTreeMap<_, _>>();
    let mut ordered = Vec::new();
    let mut placed = BTreeSet::new();
    let mut open = Vec::<String>::new();

    fn visit(
        entry: &WebBootEntry,
        rows_by_id: &BTreeMap<String, WebBootEntry>,
        ordered: &mut Vec<WebBootEntry>,
        placed: &mut BTreeSet<String>,
        open: &mut Vec<String>,
    ) -> Result<(), String> {
        if placed.contains(&entry.id) {
            return Ok(());
        }
        if let Some(cycle_start) = open.iter().position(|id| id == &entry.id) {
            let mut cycle = open[cycle_start..].to_vec();
            cycle.push(entry.id.clone());
            return Err(format!(
                "client-modules: module graph cycle {} — a requested package row must precede its consumers, and factory-form CJS cannot deliver partial exports",
                cycle.join(" -> ")
            ));
        }
        open.push(entry.id.clone());
        for name in entry.external.clone().unwrap_or_default() {
            let dependency = rows_by_id
                .get(&name)
                .or_else(|| rows_by_id.get(strip_client_suffix(&name)));
            if dependency.is_some_and(|dependency| dependency.id == entry.id) {
                return Err(format!(
                    "client-modules: \"{}\" requests module \"{name}\" that it answers itself — a row must not declare its own package in dsh.client.external",
                    entry.id
                ));
            }
            if let Some(dependency) = dependency {
                visit(dependency, rows_by_id, ordered, placed, open)?;
            }
        }
        open.pop();
        placed.insert(entry.id.clone());
        ordered.push(entry.clone());
        Ok(())
    }

    for entry in entries {
        visit(entry, &rows_by_id, &mut ordered, &mut placed, &mut open)?;
    }
    Ok(ordered)
}

/// Structured index-injection row used by web carriers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IndexInjection {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

/// The boot protocol as index injection rows.
pub fn boot_injections(graph: &WebBootGraph) -> Vec<IndexInjection> {
    let bootstrap_id = serde_json::to_string(CLIENT_MODULES_ID).expect("string serializes");
    let queue = format!(
        "(()=>{{\nconst pendingQueue=[]\nwindow.__ModuleLoader__={{\n  mode:\"queue\",\n  pendingQueue,\n  load(registration){{pendingQueue.push(registration)}},\n  create(options){{\n    if(this.mode!==\"queue\")throw new Error(\"client-modules: window.__ModuleLoader__.create called after module-system boot\")\n    const index=pendingQueue.findIndex(registration=>registration.id==={bootstrap_id})\n    const registration=pendingQueue[index]\n    if(registration===undefined)throw new Error(\"client-modules: HTML did not preload {CLIENT_MODULES_ID}/client.js\")\n    pendingQueue.splice(index,1)\n    const exports=registration.factory(specifier=>{{\n      throw new Error('client-modules: {CLIENT_MODULES_ID}/client.js requested external \"'+specifier+'\" before the module system existed')\n    }})\n    if(typeof exports!==\"object\"||exports===null||typeof exports.createClientModuleSystem!==\"function\"||typeof exports.apply!==\"function\"){{\n      throw new Error(\"client-modules: {CLIENT_MODULES_ID}/client.js did not export the bootstrap module face\")\n    }}\n    return exports.createClientModuleSystem(this,{{id:registration.id,exports}},options)\n  }}\n}}\n}})()"
    );
    let mut rows = vec![IndexInjection {
        kind: "script".to_owned(),
        placement: Some("head".to_owned()),
        text: Some(queue),
        src: None,
        name: None,
        value: None,
    }];
    for batch in graph
        .batches
        .iter()
        .filter(|batch| batch.phase == WebBootBatchPhase::Application)
    {
        rows.push(IndexInjection {
            kind: "script-preload".to_owned(),
            placement: None,
            text: None,
            src: Some(batch.url.clone()),
            name: None,
            value: None,
        });
    }
    for batch in graph
        .batches
        .iter()
        .filter(|batch| batch.phase == WebBootBatchPhase::Bootstrap)
    {
        rows.push(IndexInjection {
            kind: "script-src".to_owned(),
            placement: Some("head".to_owned()),
            text: None,
            src: Some(batch.url.clone()),
            name: None,
            value: None,
        });
    }
    rows.push(IndexInjection {
        kind: "global".to_owned(),
        placement: None,
        text: None,
        src: None,
        name: Some("__DSH_BOOT__".to_owned()),
        value: serde_json::to_value(graph).ok(),
    });
    rows
}

#[derive(Clone, Debug, Default)]
pub struct BundleRequest {
    pub method: String,
    pub url: String,
    pub if_none_match: Option<String>,
}

#[derive(Clone, Debug)]
pub struct BundleResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Option<Vec<u8>>,
}

impl BundleResponse {
    fn status(status: u16) -> Self {
        Self {
            status,
            headers: BTreeMap::new(),
            body: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct LoaderEntrySnapshot {
    pub name: String,
    pub base_url: String,
    pub disabled: bool,
    pub has_fiber: bool,
    /// Native Loader resolution result when available. Bare specifiers can also
    /// be resolved by the node_modules walk below from the entry's base URL.
    pub module_path: Option<PathBuf>,
}

struct RegistryState {
    table: BTreeMap<String, WebPluginRecord>,
    table_order: Vec<String>,
    sources: BTreeMap<String, ClientPackageSource>,
    responses: BTreeMap<String, LazyResponse>,
    batch_responses: BTreeMap<String, LazyResponse>,
    previous_batch_responses: BTreeMap<String, LazyResponse>,
    composed: Option<WebBootGraph>,
}

impl RegistryState {
    fn new() -> Self {
        Self {
            table: BTreeMap::new(),
            table_order: Vec::new(),
            sources: BTreeMap::new(),
            responses: BTreeMap::new(),
            batch_responses: BTreeMap::new(),
            previous_batch_responses: BTreeMap::new(),
            composed: None,
        }
    }

    fn records(&self) -> Vec<WebPluginRecord> {
        self.table_order
            .iter()
            .filter_map(|id| self.table.get(id).cloned())
            .collect()
    }
}

type RegistryListener = Arc<dyn Fn() + Send + Sync>;
type RebuildListener = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// The web plugin table service: normalized package records, wire composition,
/// bundle/chunk/asset responses, rebuild hooks, and graph subscriptions.
pub struct ClientModuleRegistry {
    release: WebBootRelease,
    state: Mutex<RegistryState>,
    synced_config: SyncedConfigPublisher,
    rebuild_listeners: Arc<Mutex<Vec<RebuildListener>>>,
    graph_listeners: Arc<Mutex<Vec<RegistryListener>>>,
}

impl ClientModuleRegistry {
    pub fn new(release: WebBootRelease) -> Result<Self, String> {
        let this = Self {
            release,
            state: Mutex::new(RegistryState::new()),
            synced_config: SyncedConfigPublisher::new(),
            rebuild_listeners: Arc::new(Mutex::new(Vec::new())),
            graph_listeners: Arc::new(Mutex::new(Vec::new())),
        };
        let mut state = this.state.lock().expect("client registry poisoned");
        let graph = this.compose_locked(&mut state)?;
        state.composed = Some(graph);
        drop(state);
        Ok(this)
    }

    /// Construct the registry as a shared service and wire synced-value
    /// republication exactly as the host constructor does: only rows and the
    /// graph revision change; batch artifacts and prior generations stay.
    pub fn new_arc(release: WebBootRelease) -> Result<Arc<Self>, String> {
        let registry = Arc::new(Self::new(release)?);
        let weak = Arc::downgrade(&registry);
        let _subscription_disposer = registry.synced_config.subscribe_changed(move || {
            let Some(registry) = weak.upgrade() else {
                return;
            };
            let recomposed = {
                let mut state = registry.state.lock().expect("client registry poisoned");
                if let Some(composed) = state.composed.clone() {
                    let records_map = state
                        .table
                        .iter()
                        .map(|(id, record)| (id.clone(), record.loader_name.clone()))
                        .collect::<BTreeMap<_, _>>();
                    let rows = registry
                        .synced_config
                        .apply(&composed.entries, &records_map);
                    let rev = short_hash(
                        &serde_json::to_string(&serde_json::json!({
                            "entries": rows,
                            "batches": composed.batches,
                        }))
                        .expect("graph hash input serializes"),
                    );
                    state.composed = Some(WebBootGraph {
                        rev,
                        release: composed.release.clone(),
                        entries: rows,
                        batches: composed.batches.clone(),
                    });
                    true
                } else {
                    false
                }
            };
            if recomposed {
                registry.notify_graph_changed();
            }
        });
        // The publisher owns the listener; dropping this closure value is not cancellation.
        drop(_subscription_disposer);
        Ok(registry)
    }

    /// Current composed entry graph (stable data between recompositions).
    pub fn graph(&self) -> WebBootGraph {
        self.state
            .lock()
            .expect("client registry poisoned")
            .composed
            .clone()
            .expect("registry constructor composes a graph")
    }

    pub fn graph_for(&self, principal: Option<&Principal>) -> WebBootGraph {
        self.synced_config.graph_for(&self.graph(), principal)
    }

    pub fn synced_config_publisher(&self) -> &SyncedConfigPublisher {
        &self.synced_config
    }

    /// Absolute path of an entry's client bundle, or `None` for an unknown id.
    pub fn client_path(&self, id: &str) -> Option<String> {
        self.state
            .lock()
            .expect("client registry poisoned")
            .table
            .get(id)
            .map(|record| record.meta.client_path.clone())
    }

    /// Copy of the artifact baseline recorded with one entry's bundle.
    pub fn artifact_baseline(&self, id: &str) -> Option<ClientArtifactBaseline> {
        self.state
            .lock()
            .expect("client registry poisoned")
            .table
            .get(id)
            .map(|record| record.baseline.clone())
    }

    /// Insert or replace one already resolved immutable package record.
    pub fn upsert_package_record(&self, record: WebPluginRecord) -> Result<bool, String> {
        let mut state = self.state.lock().expect("client registry poisoned");
        let id = record.entry.id.clone();
        if !state.table.contains_key(&id) {
            state.table_order.push(id.clone());
        }
        state.table.insert(id, record);
        let graph = self.compose_locked(&mut state)?;
        state.composed = Some(graph);
        drop(state);
        self.notify_graph_changed();
        Ok(true)
    }

    pub fn remove_package(&self, id: &str) -> Result<bool, String> {
        let mut state = self.state.lock().expect("client registry poisoned");
        if state.table.remove(id).is_none() {
            return Ok(false);
        }
        state.table_order.retain(|candidate| candidate != id);
        let graph = self.compose_locked(&mut state)?;
        state.composed = Some(graph);
        drop(state);
        self.notify_graph_changed();
        Ok(true)
    }

    /// Read one package manifest's `dsh.client` declaration and `./client` export.
    pub fn resolve_manifest(
        &self,
        manifest_path: &Path,
    ) -> Result<Option<ResolvedPkgMeta>, String> {
        let body = fs::read_to_string(manifest_path).map_err(|error| {
            format!(
                "client-modules: cannot read {}: {error}",
                manifest_path.display()
            )
        })?;
        let pkg: Value = serde_json::from_str(&body).map_err(|error| {
            format!(
                "client-modules: cannot parse {}: {error}",
                manifest_path.display()
            )
        })?;
        let package_name = pkg
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                format!(
                    "client-modules: {} has no string package name",
                    manifest_path.display()
                )
            })?
            .to_owned();
        let declaration = parse_dsh_client(
            &package_name,
            pkg.get("dsh")
                .and_then(Value::as_object)
                .and_then(|dsh| dsh.get("client")),
        )?;
        let Some(declaration) = declaration else {
            return Ok(None);
        };
        if declaration.platform != "web" {
            return Ok(None);
        }
        let Some(client_rel) = client_export_of(&package_name, pkg.get("exports"))? else {
            return Err(format!(
                "client-modules: {package_name} declares dsh.client but exports no \"./client\" bundle"
            ));
        };
        let client_path = manifest_path
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .join(client_rel)
            .to_string_lossy()
            .into_owned();
        Ok(Some(ResolvedPkgMeta {
            package_name,
            meta: PkgMeta {
                client_path,
                manifest_path: manifest_path.to_string_lossy().into_owned(),
                inject: declaration.inject,
                external: declaration.external.unwrap_or_default(),
                immediately: declaration.immediately == Some(true),
            },
        }))
    }

    /// Reconcile one resolved source. Unchanged manifest and artifact metadata
    /// leave the published graph untouched and do not reread bundle bytes.
    pub fn reconcile_package_source(&self, source: &ClientPackageSource) -> Result<bool, String> {
        let baseline =
            self.read_client_bundle(&source.package_name, &source.meta.client_path, || {
                capture_artifact_baseline(&source.meta.client_path)
            })?;
        let fields = WebBootRowFields {
            inject: source.meta.inject.clone(),
            external: source.meta.external.clone(),
            immediately: source.meta.immediately,
        };
        let entry = graph_row(&source.package_name, &artifact_revision(&baseline), &fields);
        let unchanged = {
            let state = self.state.lock().expect("client registry poisoned");
            state
                .table
                .get(&source.package_name)
                .is_some_and(|current| {
                    current.source_key == source.source_key
                        && current.meta == source.meta
                        && current.entry == entry
                })
        };
        if unchanged {
            return Ok(false);
        }
        let bundle =
            self.read_client_bundle(&source.package_name, &source.meta.client_path, || {
                fs::read(&source.meta.client_path).map_err(|error| error.to_string())
            })?;
        self.upsert_package_record(WebPluginRecord {
            entry,
            loader_name: source.loader_name.clone(),
            source_key: source.source_key.clone(),
            meta: source.meta.clone(),
            bundle: Arc::new(bundle),
            baseline,
        })
    }

    /// Publish one completed bundle generation (the HMR watch registration hook).
    pub fn rebuilt(&self, id: &str) -> Result<Option<String>, String> {
        let (record, baseline, rev) = {
            let state = self.state.lock().expect("client registry poisoned");
            let Some(record) = state.table.get(id).cloned() else {
                return Ok(None);
            };
            let baseline = capture_artifact_baseline(&record.meta.client_path)
                .map_err(|error| self.missing_bundle_error(id, &record.meta.client_path, error))?;
            let rev = artifact_revision(&baseline);
            (record, baseline, rev)
        };
        if rev == record.entry.rev {
            return Ok(Some(rev));
        }
        let bundle = fs::read(&record.meta.client_path).map_err(|error| {
            self.missing_bundle_error(id, &record.meta.client_path, error.to_string())
        })?;
        let mut replacement = record.clone();
        replacement.baseline = baseline;
        replacement.entry = graph_row(
            id,
            &rev,
            &WebBootRowFields {
                inject: replacement.meta.inject.clone(),
                external: replacement.meta.external.clone(),
                immediately: replacement.meta.immediately,
            },
        );
        replacement.bundle = Arc::new(bundle);
        {
            let mut state = self.state.lock().expect("client registry poisoned");
            state.table.insert(id.to_owned(), replacement);
            let graph = self.compose_locked(&mut state)?;
            state.composed = Some(graph);
        }
        for listener in self
            .rebuild_listeners
            .lock()
            .expect("rebuild listeners poisoned")
            .clone()
        {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener(id, &rev)));
        }
        self.notify_graph_changed();
        Ok(Some(rev))
    }

    pub fn on_rebuilt(
        &self,
        listener: impl Fn(&str, &str) + Send + Sync + 'static,
    ) -> impl FnOnce() {
        let listener: RebuildListener = Arc::new(listener);
        self.rebuild_listeners
            .lock()
            .expect("rebuild listeners poisoned")
            .push(Arc::clone(&listener));
        let listeners = Arc::clone(&self.rebuild_listeners);
        move || {
            listeners
                .lock()
                .expect("rebuild listeners poisoned")
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        }
    }

    pub fn on_graph_changed(&self, listener: impl Fn() + Send + Sync + 'static) -> impl FnOnce() {
        let listener: RegistryListener = Arc::new(listener);
        self.graph_listeners
            .lock()
            .expect("graph listeners poisoned")
            .push(Arc::clone(&listener));
        let listeners = Arc::clone(&self.graph_listeners);
        move || {
            listeners
                .lock()
                .expect("graph listeners poisoned")
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        }
    }

    /// Serve an advertised revisioned bundle, source map, chunk, or package asset.
    pub async fn fetch_bundle(&self, request: &BundleRequest) -> BundleResponse {
        self.bundle_resource(
            &request.method,
            &request.url,
            request.if_none_match.as_deref(),
        )
    }

    /// Activation pass over the complete Loader enumeration. This is the
    /// explicit native counterpart of the constructor's initial synchronous flush.
    pub fn activate_entries(
        &self,
        entries: &[LoaderEntrySnapshot],
    ) -> Result<(), ClientPackageCompositionError> {
        let dirty = entries
            .iter()
            .map(|entry| entry.name.clone())
            .collect::<Vec<_>>();
        let failures = self.reconcile_entries(entries, dirty);
        if failures.is_empty() {
            Ok(())
        } else {
            Err(ClientPackageCompositionError { failures })
        }
    }

    /// Reconcile dirty Loader entry names against one snapshot of the Loader
    /// enumeration. Enumeration/order failures are returned per batch; one
    /// broken package does not poison the others.
    pub fn reconcile_entries(
        &self,
        entries: &[LoaderEntrySnapshot],
        dirty_names: impl IntoIterator<Item = String>,
    ) -> Vec<String> {
        let mut errors = Vec::new();
        let mut changed = false;
        let mut by_name: BTreeMap<String, Vec<LoaderEntrySnapshot>> = BTreeMap::new();
        for entry in entries {
            by_name
                .entry(entry.name.clone())
                .or_default()
                .push(entry.clone());
        }
        for entry_name in dirty_names {
            let same_name = by_name.get(&entry_name).cloned().unwrap_or_default();
            match self.process_one(&entry_name, &same_name) {
                Ok((entry_changed, entry_errors)) => {
                    changed |= entry_changed;
                    errors.extend(entry_errors);
                }
                Err(error) => errors.push(error),
            }
        }
        if changed {
            let result = {
                let mut state = self.state.lock().expect("client registry poisoned");
                match self.compose_locked(&mut state) {
                    Ok(graph) => {
                        state.composed = Some(graph);
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            };
            match result {
                Ok(()) => self.notify_graph_changed(),
                Err(error) => errors.push(error),
            }
        }
        errors
    }

    fn process_one(
        &self,
        entry_name: &str,
        entries: &[LoaderEntrySnapshot],
    ) -> Result<(bool, Vec<String>), String> {
        let mut next_sources = BTreeMap::new();
        for entry in entries {
            if !entry.has_fiber || entry.disabled {
                continue;
            }
            if let Some(source) = self.resolve_entry_source(entry)? {
                next_sources.insert(source.source_key.clone(), source);
            }
        }

        let mut affected = BTreeSet::new();
        {
            let mut state = self.state.lock().expect("client registry poisoned");
            let stale = state
                .sources
                .iter()
                .filter(|(_, source)| source.loader_name == entry_name)
                .map(|(key, source)| (key.clone(), source.package_name.clone()))
                .collect::<Vec<_>>();
            for (key, package) in stale {
                affected.insert(package);
                if !next_sources.contains_key(&key) {
                    state.sources.remove(&key);
                }
            }
            for (key, source) in next_sources {
                affected.insert(source.package_name.clone());
                state.sources.insert(key, source);
            }
        }

        let mut changed = false;
        let mut errors = Vec::new();
        for package in affected {
            match self.reconcile_package_by_name(&package) {
                Ok(true) => changed = true,
                Ok(false) => {}
                Err(error) => errors.push(error),
            }
        }
        Ok((changed, errors))
    }

    /// Resolve the package manifest of one active Loader row. The row's module
    /// resolution result is authoritative; bare specifiers fall back to the
    /// nearest node_modules chain of the owning base URL.
    fn resolve_entry_source(
        &self,
        entry: &LoaderEntrySnapshot,
    ) -> Result<Option<ClientPackageSource>, String> {
        if entry.base_url.is_empty() {
            return Err(format!(
                "client-modules: loader entry {} has no resolution base URL",
                entry.name
            ));
        }
        let Some((manifest_path, package_name)) = self.locate_package_json(entry) else {
            return Ok(None);
        };
        let Some(resolved) = self.resolve_manifest(&manifest_path)? else {
            return Ok(None);
        };
        if resolved.package_name != package_name {
            return Ok(None);
        }
        let source_key = format!("{}\0{}", entry.base_url, entry.name);
        Ok(Some(ClientPackageSource {
            package_name: resolved.package_name,
            meta: resolved.meta,
            loader_name: entry.name.clone(),
            base_url: entry.base_url.clone(),
            source_key,
        }))
    }

    fn locate_package_json(&self, entry: &LoaderEntrySnapshot) -> Option<(PathBuf, String)> {
        if entry.name.starts_with("cordis:") {
            return None;
        }
        let path_like = entry.name.starts_with('.')
            || entry.name.starts_with("file:")
            || Path::new(&entry.name).is_absolute();
        let expected = if path_like {
            None
        } else {
            exact_package_specifier(&entry.name)
        };
        if !path_like && expected.is_none() {
            return None;
        }
        if let Some(module_path) = &entry.module_path {
            return nearest_package(module_path, expected);
        }
        if path_like {
            let base = Url::parse(&entry.base_url).ok()?;
            let resolved = if entry.name.starts_with("file:") {
                Url::parse(&entry.name).ok()?
            } else if Path::new(&entry.name).is_absolute() {
                Url::from_file_path(Path::new(&entry.name)).ok()?
            } else {
                base.join(&entry.name).ok()?
            };
            return nearest_package(&resolved.to_file_path().ok()?, expected);
        }
        let expected = expected?;
        let base_path = Url::parse(&entry.base_url)
            .ok()
            .and_then(|url| url.to_file_path().ok())
            .unwrap_or_else(|| PathBuf::from(&entry.base_url));
        let mut dir = if base_path.is_dir() {
            base_path
        } else {
            base_path.parent()?.to_path_buf()
        };
        loop {
            let mut package_path = dir.join("node_modules");
            for segment in expected.split('/') {
                package_path.push(segment);
            }
            package_path.push("package.json");
            if package_path.is_file() {
                return Some((package_path, expected.to_owned()));
            }
            if !dir.pop() {
                return None;
            }
        }
    }

    fn reconcile_package_by_name(&self, package_name: &str) -> Result<bool, String> {
        let sources = {
            let state = self.state.lock().expect("client registry poisoned");
            state
                .sources
                .values()
                .filter(|source| source.package_name == package_name)
                .cloned()
                .collect::<Vec<_>>()
        };
        if sources.len() > 1 {
            let locations = sources
                .iter()
                .map(|source| {
                    format!(
                        "{} from {}",
                        serde_json::to_string(&source.loader_name).expect("string serializes"),
                        source.base_url
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "client-modules: package {package_name} resolves from multiple active Loader sources: {locations}; remove one entry"
            ));
        }
        let Some(source) = sources.into_iter().next() else {
            let mut state = self.state.lock().expect("client registry poisoned");
            let removed = state.table.remove(package_name).is_some();
            state.table_order.retain(|id| id != package_name);
            return Ok(removed);
        };
        let baseline = self.read_client_bundle(package_name, &source.meta.client_path, || {
            capture_artifact_baseline(&source.meta.client_path)
        })?;
        let fields = WebBootRowFields {
            inject: source.meta.inject.clone(),
            external: source.meta.external.clone(),
            immediately: source.meta.immediately,
        };
        let entry = graph_row(package_name, &artifact_revision(&baseline), &fields);
        let unchanged = {
            let state = self.state.lock().expect("client registry poisoned");
            state.table.get(package_name).is_some_and(|current| {
                current.source_key == source.source_key
                    && current.meta == source.meta
                    && current.entry == entry
            })
        };
        if unchanged {
            return Ok(false);
        }
        let bundle = self.read_client_bundle(package_name, &source.meta.client_path, || {
            fs::read(&source.meta.client_path).map_err(|error| error.to_string())
        })?;
        let mut state = self.state.lock().expect("client registry poisoned");
        if !state.table.contains_key(package_name) {
            state.table_order.push(package_name.to_owned());
        }
        state.table.insert(
            package_name.to_owned(),
            WebPluginRecord {
                entry,
                loader_name: source.loader_name,
                source_key: source.source_key,
                meta: source.meta,
                bundle: Arc::new(bundle),
                baseline,
            },
        );
        Ok(true)
    }

    fn missing_bundle_error(&self, package_name: &str, client_path: &str, cause: String) -> String {
        MissingClientBundleError {
            package_name: package_name.to_owned(),
            client_path: client_path.to_owned(),
            cause,
        }
        .to_string()
    }

    fn read_client_bundle<T>(
        &self,
        package_name: &str,
        client_path: &str,
        read: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        read().map_err(|error| {
            if error.contains("No such file") || error.contains("entity not found") {
                self.missing_bundle_error(package_name, client_path, error)
            } else {
                error
            }
        })
    }

    fn compose_locked(&self, state: &mut RegistryState) -> Result<WebBootGraph, String> {
        let records = state.records();
        let entries = order_by_module_graph(
            &records
                .iter()
                .map(|record| record.entry.clone())
                .collect::<Vec<_>>(),
        )?;
        let bootstrap_ids = [CLIENT_MODULES_ID.to_owned()]
            .into_iter()
            .filter(|id| state.table.contains_key(id))
            .collect::<BTreeSet<_>>();
        let bootstrap = [CLIENT_MODULES_ID.to_owned()]
            .iter()
            .filter_map(|id| state.table.get(id).cloned())
            .collect::<Vec<_>>();
        let application = entries
            .iter()
            .filter(|entry| !bootstrap_ids.contains(&entry.id))
            .filter_map(|entry| state.table.get(&entry.id).cloned())
            .collect::<Vec<_>>();
        let mut artifacts = Vec::new();
        for records in partition_combo_records(&bootstrap)? {
            artifacts.push(build_batch(WebBootBatchPhase::Bootstrap, &records));
        }
        for records in partition_combo_records(&application)? {
            artifacts.push(build_batch(WebBootBatchPhase::Application, &records));
        }

        let mut batch_responses = BTreeMap::new();
        for artifact in &artifacts {
            batch_responses.insert(
                artifact.artifact.url.clone(),
                state
                    .responses
                    .get(&artifact.artifact.url)
                    .cloned()
                    .unwrap_or(LazyResponse {
                        content_type: "text/javascript; charset=utf-8".to_owned(),
                        body: artifact.artifact.script_body.clone(),
                    }),
            );
            batch_responses.insert(
                artifact.artifact.source_map_url.clone(),
                state
                    .responses
                    .get(&artifact.artifact.source_map_url)
                    .cloned()
                    .unwrap_or(LazyResponse {
                        content_type: "application/json; charset=utf-8".to_owned(),
                        body: artifact.artifact.source_map_body.clone(),
                    }),
            );
        }
        let mut responses = batch_responses.clone();
        for record in &records {
            let artifact =
                build_combo(std::slice::from_ref(record), Some(record.entry.rev.clone()));
            responses.entry(artifact.url.clone()).or_insert_with(|| {
                state
                    .responses
                    .get(&artifact.url)
                    .cloned()
                    .unwrap_or(LazyResponse {
                        content_type: "text/javascript; charset=utf-8".to_owned(),
                        body: artifact.script_body.clone(),
                    })
            });
            responses
                .entry(artifact.source_map_url.clone())
                .or_insert_with(|| {
                    state
                        .responses
                        .get(&artifact.source_map_url)
                        .cloned()
                        .unwrap_or(LazyResponse {
                            content_type: "application/json; charset=utf-8".to_owned(),
                            body: artifact.source_map_body.clone(),
                        })
                });
        }
        for (resource_url, response) in &state.responses {
            if let Ok(url) = Url::parse(&format!("http://x{resource_url}")) {
                if self.chunk_request_in(&url, &state.table).is_some() {
                    responses.insert(resource_url.clone(), response.clone());
                }
            }
        }
        let previous_batch_responses =
            std::mem::replace(&mut state.batch_responses, batch_responses);
        state.previous_batch_responses = previous_batch_responses;
        state.responses = responses;

        let batches = artifacts
            .iter()
            .map(|artifact| artifact.descriptor.clone())
            .collect::<Vec<_>>();
        let records_map = state
            .table
            .iter()
            .map(|(id, record)| (id.clone(), record.loader_name.clone()))
            .collect::<BTreeMap<_, _>>();
        let rows = self.synced_config.apply(&entries, &records_map);
        let rev = short_hash(
            &serde_json::to_string(&serde_json::json!({
                "entries": rows,
                "batches": batches,
            }))
            .expect("graph hash input serializes"),
        );
        Ok(WebBootGraph {
            rev,
            release: Some(self.release.clone()),
            entries: rows,
            batches,
        })
    }

    fn notify_graph_changed(&self) {
        for listener in self
            .graph_listeners
            .lock()
            .expect("graph listeners poisoned")
            .clone()
        {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener()));
        }
    }

    fn chunk_request_in(
        &self,
        request_url: &Url,
        table: &BTreeMap<String, WebPluginRecord>,
    ) -> Option<(WebPluginRecord, String, bool, String)> {
        let resource_url = format!(
            "{}{}",
            request_url.path(),
            request_url
                .query()
                .map_or(String::new(), |query| format!("?{query}"))
        );
        for record in table.values() {
            let prefix = format!("/plugins/{}/", record.entry.id);
            if !request_url.path().starts_with(&prefix) {
                continue;
            }
            let requested = &request_url.path()[prefix.len()..];
            let source_map = requested.ends_with(".map");
            let file_name = if source_map {
                &requested[..requested.len() - 4]
            } else {
                requested
            };
            if !valid_client_chunk_host(file_name)
                || file_name == "client.node.js"
                || file_name.starts_with("client.node.")
            {
                return None;
            }
            if resource_url
                != chunk_url_host(&record.entry.id, file_name, &record.entry.rev, source_map)
            {
                return None;
            }
            return Some((
                record.clone(),
                file_name.to_owned(),
                source_map,
                resource_url,
            ));
        }
        None
    }

    fn chunk_response(&self, request_url: &Url, state: &mut RegistryState) -> Option<LazyResponse> {
        let (record, file_name, source_map, resource_url) =
            self.chunk_request_in(request_url, &state.table)?;
        let client_path = Path::new(&record.meta.client_path)
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .join(&file_name)
            .to_string_lossy()
            .into_owned();
        if !Path::new(&client_path).exists() {
            return None;
        }
        let source_map_url = chunk_map_reference(&file_name, &record.entry.rev);
        let resource = ComboResource {
            id: record.entry.id.clone(),
            rev: record.entry.rev.clone(),
            client_path: client_path.clone(),
            file_name: file_name.clone(),
            bundle: Arc::new(Vec::new()),
        };
        let response = if source_map {
            LazyResponse {
                content_type: "application/json; charset=utf-8".to_owned(),
                body: LazyBody::new(Arc::new(move || {
                    let mut resource = resource.clone();
                    resource.bundle =
                        Arc::new(fs::read(&client_path).map_err(|error| error.to_string())?);
                    build_combo_source_map(&[resource], &file_name)
                })),
            }
        } else {
            LazyResponse {
                content_type: "text/javascript; charset=utf-8".to_owned(),
                body: LazyBody::new(Arc::new(move || {
                    let mut resource = resource.clone();
                    resource.bundle = Arc::new(
                        fs::read(&resource.client_path).map_err(|error| error.to_string())?,
                    );
                    Ok(build_combo_script(&[resource], &source_map_url))
                })),
            }
        };
        state.responses.insert(resource_url, response.clone());
        Some(response)
    }

    fn parse_asset_path(pathname: &str) -> Option<(String, String)> {
        let rest = pathname.strip_prefix("/plugins/")?;
        let parts = rest.split('/').collect::<Vec<_>>();
        if parts.len() < 3 {
            return None;
        }
        let (package_name, assets_index) = if parts[0].starts_with('@') {
            if parts.len() < 4 {
                return None;
            }
            (format!("{}/{}", parts[0], parts[1]), 2)
        } else {
            if parts[0].starts_with('@') || parts[0].is_empty() {
                return None;
            }
            (parts[0].to_owned(), 1)
        };
        if parts.get(assets_index) != Some(&PACKAGE_ASSET_SEGMENT) {
            return None;
        }
        Some((package_name, parts[assets_index + 1..].join("/")))
    }

    fn asset_response(
        &self,
        method: &str,
        record: Option<&WebPluginRecord>,
        asset_path: &str,
        if_none_match: Option<&str>,
    ) -> BundleResponse {
        let Some(record) = record else {
            return BundleResponse::status(404);
        };
        if asset_path.is_empty() {
            return BundleResponse::status(404);
        }
        let Ok(decoded) = percent_decode_str(asset_path).decode_utf8() else {
            return BundleResponse::status(404);
        };
        let decoded_path = PathBuf::from(decoded.as_ref());
        if decoded_path.is_absolute()
            || decoded_path
                .components()
                .any(|component| matches!(component, std::path::Component::ParentDir))
        {
            return BundleResponse::status(404);
        }
        let file = Path::new(&record.meta.manifest_path)
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .join("lib/assets")
            .join(decoded_path);
        if !file.is_file() {
            return BundleResponse::status(404);
        }
        let Some(media_type) = package_asset_media_type(&file.to_string_lossy()) else {
            return BundleResponse::status(404);
        };
        let mut headers = [
            ("content-type".to_owned(), media_type.to_owned()),
            ("cache-control".to_owned(), IMMUTABLE_CACHE.to_owned()),
            ("etag".to_owned(), format!("\"{asset_path}\"")),
            ("x-content-type-options".to_owned(), "nosniff".to_owned()),
        ]
        .into_iter()
        .collect::<BTreeMap<_, _>>();
        if media_type == "image/svg+xml" {
            headers.insert(
                "content-security-policy".to_owned(),
                "script-src 'none'".to_owned(),
            );
        }
        if if_none_match == headers.get("etag").map(String::as_str) {
            return BundleResponse {
                status: 304,
                headers,
                body: None,
            };
        }
        let body = if method == "HEAD" {
            None
        } else {
            match fs::read(&file) {
                Ok(body) => Some(body),
                Err(_) => return BundleResponse::status(404),
            }
        };
        BundleResponse {
            status: 200,
            headers,
            body,
        }
    }

    /// Answer one `/plugins` request in the source's exact resource precedence.
    pub fn bundle_resource(
        &self,
        method: &str,
        url: &str,
        if_none_match: Option<&str>,
    ) -> BundleResponse {
        if method != "GET" && method != "HEAD" {
            return BundleResponse::status(405);
        }
        let request_url = Url::parse(url)
            .or_else(|_| Url::parse("http://x").expect("base parses").join(url))
            .unwrap_or_else(|_| Url::parse("http://x/").expect("base parses"));
        if let Some((package_name, asset_path)) = Self::parse_asset_path(request_url.path()) {
            let state = self.state.lock().expect("client registry poisoned");
            return self.asset_response(
                method,
                state.table.get(&package_name),
                &asset_path,
                if_none_match,
            );
        }
        let resource_url = format!(
            "{}{}",
            request_url.path(),
            request_url
                .query()
                .map_or(String::new(), |query| format!("?{query}"))
        );
        let response = {
            let mut state = self.state.lock().expect("client registry poisoned");
            state
                .responses
                .get(&resource_url)
                .cloned()
                .or_else(|| state.previous_batch_responses.get(&resource_url).cloned())
                .or_else(|| self.chunk_response(&request_url, &mut state))
        };
        if let Some(response) = response {
            let body = if method == "HEAD" {
                None
            } else {
                match response.body.body() {
                    Ok(body) => Some(body),
                    Err(_) => return BundleResponse::status(404),
                }
            };
            return BundleResponse {
                status: 200,
                headers: [
                    ("content-type".to_owned(), response.content_type),
                    ("cache-control".to_owned(), IMMUTABLE_CACHE.to_owned()),
                ]
                .into_iter()
                .collect(),
                body,
            };
        }
        BundleResponse::status(404)
    }
}

fn valid_client_chunk_host(file_name: &str) -> bool {
    let Some(rest) = file_name.strip_prefix("client.") else {
        return false;
    };
    let Some(stem) = rest.strip_suffix(".js") else {
        return false;
    };
    let mut chars = stem.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && stem
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

pub fn capture_artifact_baseline(client_path: &str) -> Result<ClientArtifactBaseline, String> {
    let metadata = fs::metadata(client_path).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        return Ok(ClientArtifactBaseline {
            path: client_path.to_owned(),
            mtime_ms: metadata.mtime() as f64 * 1000.0 + metadata.mtime_nsec() as f64 / 1_000_000.0,
            ctime_ms: metadata.ctime() as f64 * 1000.0 + metadata.ctime_nsec() as f64 / 1_000_000.0,
            size: metadata.size() as f64,
        });
    }
    #[cfg(not(unix))]
    {
        let millis = |time: std::io::Result<std::time::SystemTime>| {
            time.ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0.0, |duration| duration.as_secs_f64() * 1000.0)
        };
        return Ok(ClientArtifactBaseline {
            path: client_path.to_owned(),
            mtime_ms: millis(metadata.modified()),
            ctime_ms: millis(metadata.created()),
            size: metadata.len() as f64,
        });
    }
}

/// Locate the nearest ancestor package manifest, optionally requiring its package name.
pub fn nearest_package(
    module_path: &Path,
    expected_package_name: Option<&str>,
) -> Option<(PathBuf, String)> {
    let mut dir = if module_path.is_dir() {
        module_path.to_path_buf()
    } else {
        module_path.parent()?.to_path_buf()
    };
    loop {
        let candidate = dir.join("package.json");
        if candidate.exists() {
            if let Ok(body) = fs::read_to_string(&candidate) {
                if let Ok(pkg) = serde_json::from_str::<Value>(&body) {
                    if let Some(name) = pkg.get("name").and_then(Value::as_str) {
                        if expected_package_name.map_or(true, |expected| expected == name) {
                            return Some((candidate, name.to_owned()));
                        }
                    }
                }
            }
        }
        if !dir.pop() {
            return None;
        }
    }
}

pub fn exact_specifier_package(specifier: &str) -> Option<&str> {
    exact_package_specifier(specifier)
}
