//! Plugin market index format 1 validation and install arguments.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt::{self, Display, Formatter};

use dsh_prelude::serde_json::{Map, Value};
use dsh_util_package_manifest::LocalizedText;
use url::Url;

use super::semver::{compare_exact, parse_exact, valid_npm_range};
use super::types::{
    MarketDeclaration, MarketEngines, MarketIndex, MarketIndexMetadata, MarketInstallTarget,
    MarketPlugin, MarketPluginMetadata, MarketRepository, MarketSortKeyDeclaration,
    MarketSortOrder, MarketSource, MarketVersion,
};

/// An index that violates format 1; `path` is the JSON path of the offending value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketIndexError {
    pub path: String,
    pub reason: String,
}

impl MarketIndexError {
    /// Construct an error for the JSON path and violated rule.
    pub fn new(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            reason: reason.into(),
        }
    }

    /// JavaScript `Error.prototype.name` assigned by the TypeScript class.
    pub fn name(&self) -> &'static str {
        "MarketIndexError"
    }
}

impl Display for MarketIndexError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}", self.path, self.reason)
    }
}

impl Error for MarketIndexError {}

type MarketResult<T> = Result<T, MarketIndexError>;
type JsonObject = Map<String, Value>;

const PACKAGE_NAME_MAX_LENGTH: usize = 214;
/// Largest decoded payload of an inline `data:` icon, in bytes.
pub const MAX_INLINE_ICON_BYTES: usize = 32 * 1024;
const MAX_PUBLISH_TIMESTAMP: u64 = 100_000_000_000;

fn fail<T>(path: impl Into<String>, reason: impl Into<String>) -> MarketResult<T> {
    Err(MarketIndexError::new(path, reason))
}

fn object_at<'a>(value: Option<&'a Value>, path: &str) -> MarketResult<&'a JsonObject> {
    match value {
        Some(Value::Object(object)) => Ok(object),
        _ => fail(path, "must be an object"),
    }
}

fn string_at(value: Option<&Value>, path: &str) -> MarketResult<String> {
    match value {
        Some(Value::String(text)) if text.trim() != "" => Ok(text.clone()),
        _ => fail(path, "must be a string with a non-whitespace character"),
    }
}

fn optional<T>(
    object: &JsonObject,
    key: &str,
    path: &str,
    read: impl FnOnce(Option<&Value>, &str) -> MarketResult<T>,
) -> MarketResult<Option<T>> {
    match object.get(key) {
        Some(value) => read(Some(value), &format!("{path}.{key}")).map(Some),
        None => Ok(None),
    }
}

fn valid_language_id(text: &str) -> bool {
    // Components after the first are separated by hyphens. Scan the whole id
    // rather than using a regex so ASCII case and component bounds stay explicit.
    let mut components = text.split('-');
    let first = components.next().unwrap_or_default();
    if first.len() < 2 || first.len() > 8 || !first.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return false;
    }
    components.all(|component| {
        !component.is_empty()
            && component.len() <= 8
            && component
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    })
}

fn localized_text(value: Option<&Value>, path: &str) -> MarketResult<LocalizedText> {
    if matches!(value, Some(Value::String(_))) {
        return string_at(value, path).map(LocalizedText::Literal);
    }
    let object = object_at(value, path)?;
    let mut text = HashMap::new();
    for (language, member) in object {
        if !valid_language_id(language) {
            return fail(
                format!("{path}.{language}"),
                "must be keyed by a lowercase language id",
            );
        }
        let translated = string_at(Some(member), &format!("{path}.{language}"))?;
        text.insert(language.clone(), translated);
    }
    if !text.contains_key("en") {
        return fail(path, "must contain en");
    }
    Ok(LocalizedText::Translations(text))
}

fn declarations<T>(
    value: Option<&Value>,
    path: &str,
    read: impl Fn(&JsonObject, &str) -> MarketResult<T>,
) -> MarketResult<HashMap<String, T>> {
    let mut result = HashMap::new();
    for (id, member) in object_at(value, path)? {
        if id.is_empty() {
            return fail(path, "must not declare an empty id");
        }
        let member_path = format!("{path}.{id}");
        let member_object = object_at(Some(member), &member_path)?;
        result.insert(id.clone(), read(member_object, &member_path)?);
    }
    Ok(result)
}

fn declaration(object: &JsonObject, path: &str) -> MarketResult<MarketDeclaration> {
    Ok(MarketDeclaration {
        title: localized_text(object.get("title"), &format!("{path}.title"))?,
    })
}

fn sort_key_declaration(object: &JsonObject, path: &str) -> MarketResult<MarketSortKeyDeclaration> {
    let order = match object.get("order") {
        Some(Value::String(order)) if order == "asc" => MarketSortOrder::Asc,
        Some(Value::String(order)) if order == "desc" => MarketSortOrder::Desc,
        _ => return fail(format!("{path}.order"), "must be \"asc\" or \"desc\""),
    };
    Ok(MarketSortKeyDeclaration {
        title: localized_text(object.get("title"), &format!("{path}.title"))?,
        order,
    })
}

fn index_metadata(value: Option<&Value>, path: &str) -> MarketResult<MarketIndexMetadata> {
    let empty = JsonObject::new();
    let object = match value {
        None => &empty,
        Some(member) => object_at(Some(member), path)?,
    };
    let categories = optional(object, "categories", path, |member, at| {
        declarations(member, at, declaration)
    })?
    .unwrap_or_default();
    let labels = optional(object, "labels", path, |member, at| {
        declarations(member, at, declaration)
    })?
    .unwrap_or_default();
    let sort_keys = optional(object, "sortKeys", path, |member, at| {
        declarations(member, at, sort_key_declaration)
    })?
    .unwrap_or_default();
    Ok(MarketIndexMetadata {
        categories,
        labels,
        sort_keys,
    })
}

fn declared_id<T>(
    value: Option<&Value>,
    path: &str,
    declared: &HashMap<String, T>,
) -> MarketResult<String> {
    let id = string_at(value, path)?;
    if !declared.contains_key(&id) {
        let encoded = dsh_prelude::serde_json::to_string(&id).unwrap_or_else(|_| "\"\"".into());
        return fail(path, format!("references undeclared id {encoded}"));
    }
    Ok(id)
}

fn plugin_metadata(
    value: Option<&Value>,
    path: &str,
    index: &MarketIndexMetadata,
) -> MarketResult<MarketPluginMetadata> {
    let empty = JsonObject::new();
    let object = match value {
        None | Some(Value::Null) => &empty,
        Some(member) => object_at(Some(member), path)?,
    };

    fn field<'a, T>(
        object: &'a JsonObject,
        key: &str,
        path: &str,
        read: impl FnOnce(Option<&'a Value>, &str) -> MarketResult<T>,
    ) -> MarketResult<Option<T>> {
        if matches!(object.get(key), Some(Value::Null)) {
            return Ok(None);
        }
        match object.get(key) {
            Some(value) => read(Some(value), &format!("{path}.{key}")).map(Some),
            None => Ok(None),
        }
    }

    let category = field(object, "category", path, |member, at| {
        declared_id(member, at, &index.categories)
    })?;
    let keywords = field(object, "keywords", path, |member, at| {
        let Some(Value::Array(values)) = member else {
            return fail(at, "must be an array");
        };
        values
            .iter()
            .enumerate()
            .map(|(position, keyword)| match keyword {
                Value::String(text) => Ok(text.clone()),
                _ => fail(format!("{at}[{position}]"), "must be a string"),
            })
            .collect::<MarketResult<Vec<_>>>()
    })?
    .unwrap_or_default();
    let labels = field(object, "labels", path, |member, at| {
        let Some(Value::Array(values)) = member else {
            return fail(at, "must be an array");
        };
        let mut ids = Vec::with_capacity(values.len());
        for (position, label) in values.iter().enumerate() {
            ids.push(declared_id(
                Some(label),
                &format!("{at}[{position}]"),
                &index.labels,
            )?);
        }
        if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
            return fail(at, "must not repeat a label");
        }
        Ok(ids)
    })?
    .unwrap_or_default();
    let sort_keys = field(object, "sortKeys", path, |member, at| {
        let mut values = HashMap::new();
        for (id, sort_value) in object_at(member, at)? {
            declared_id(
                Some(&Value::String(id.clone())),
                &format!("{at}.{id}"),
                &index.sort_keys,
            )?;
            if matches!(sort_value, Value::Null) {
                continue;
            }
            let Some(number) = sort_value.as_f64() else {
                return fail(format!("{at}.{id}"), "must be a finite number");
            };
            if !number.is_finite() {
                return fail(format!("{at}.{id}"), "must be a finite number");
            }
            values.insert(id.clone(), number);
        }
        Ok(values)
    })?
    .unwrap_or_default();
    Ok(MarketPluginMetadata {
        category,
        keywords,
        labels,
        sort_keys,
    })
}

fn http_url(value: Option<&Value>, path: &str, protocols: &[&str]) -> MarketResult<Url> {
    let text = string_at(value, path)?;
    let url = match Url::parse(&text) {
        Ok(url) => url,
        Err(_) => return fail(path, "must be an absolute URL"),
    };
    let scheme = format!("{}:", url.scheme());
    if !protocols.iter().any(|protocol| *protocol == scheme) {
        return fail(path, format!("must use {}", protocols.join(" or ")));
    }
    if !url.username().is_empty() || !url.password().unwrap_or("").is_empty() {
        return fail(path, "must not contain credentials");
    }
    let href = url.as_str();
    if href.contains('?') || href.contains('#') {
        return fail(path, "must not contain a query or fragment");
    }
    Ok(url)
}

/// An absolute http(s) URL; fragments and queries are kept for npm-style homepages.
fn homepage_url(value: Option<&Value>, path: &str) -> MarketResult<String> {
    let text = string_at(value, path)?;
    let Ok(url) = Url::parse(&text) else {
        return fail(path, "must be an absolute URL");
    };
    if url.scheme() != "https" && url.scheme() != "http" {
        return fail(path, "must use https: or http:");
    }
    Ok(url.as_str().to_owned())
}

fn git_url(value: Option<&Value>, path: &str) -> MarketResult<String> {
    let text = string_at(value, path)?;
    let url = http_url(Some(&Value::String(text.clone())), path, &["https:"])?;
    if url.as_str() != text {
        return fail(path, "must be a canonical URL");
    }
    let segments: Vec<&str> = url.path().split('/').collect();
    let names_repository = segments.len() >= 3
        && segments[0].is_empty()
        && segments[1..].iter().all(|segment| !segment.is_empty());
    if !names_repository {
        return fail(
            path,
            "must name a repository with at least two path segments",
        );
    }
    let lowercase = url.path().to_ascii_lowercase();
    if lowercase.ends_with(".tgz") || lowercase.ends_with(".tar.gz") {
        return fail(path, "must name a repository, not a tarball");
    }
    Ok(url.as_str().to_owned())
}

fn package_path(value: Option<&Value>, path: &str) -> MarketResult<String> {
    let text = string_at(value, path)?;
    let invalid = text.split('/').any(|segment| {
        segment.is_empty()
            || segment == "."
            || segment == ".."
            || !segment.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'@' | b'+' | b'-')
            })
    });
    if invalid {
        return fail(
            path,
            "must be a relative directory of letters, digits, and ._@+- segments without . or ..",
        );
    }
    Ok(text)
}

fn repository(value: Option<&Value>, path: &str) -> MarketResult<MarketRepository> {
    let object = object_at(value, path)?;
    let url = http_url(
        object.get("url"),
        &format!("{path}.url"),
        &["https:", "http:"],
    )?
    .as_str()
    .to_owned();
    let directory = optional(object, "directory", path, package_path)?;
    Ok(MarketRepository { url, directory })
}

fn source(value: Option<&Value>, path: &str) -> MarketResult<MarketSource> {
    let object = object_at(value, path)?;
    match object.get("type") {
        Some(Value::String(kind)) if kind == "npm" => {
            let registry = optional(object, "registry", path, |member, at| {
                http_url(member, at, &["https:", "http:"]).map(|url| url.as_str().to_owned())
            })?;
            Ok(MarketSource::Npm { registry })
        }
        Some(Value::String(kind)) if kind == "git" => {
            let commit = string_at(object.get("commit"), &format!("{path}.commit"))?;
            if commit.len() != 40
                || !commit
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                return fail(
                    format!("{path}.commit"),
                    "must be a lowercase 40-hex-digit commit SHA",
                );
            }
            let package_dir = optional(object, "path", path, package_path)?;
            Ok(MarketSource::Git {
                url: git_url(object.get("url"), &format!("{path}.url"))?,
                commit,
                path: package_dir,
            })
        }
        _ => fail(format!("{path}.type"), "must be \"npm\" or \"git\""),
    }
}

fn engines(value: Option<&Value>, path: &str) -> MarketResult<MarketEngines> {
    let object = object_at(value, path)?;
    let dsh = optional(object, "dsh", path, |member, at| {
        let range = string_at(member, at)?;
        if range.starts_with("workspace:") {
            return fail(at, "must not be a workspace: range");
        }
        if !valid_npm_range(&range) {
            return fail(at, "must be a SemVer range");
        }
        Ok(range)
    })?;
    Ok(MarketEngines { dsh })
}

fn valid_base64_payload(payload: &str) -> bool {
    if payload.is_empty() || payload.len() % 4 != 0 {
        return false;
    }
    let bytes = payload.as_bytes();
    for (position, byte) in bytes.iter().enumerate() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/') {
            continue;
        }
        if *byte == b'=' && position >= bytes.len().saturating_sub(2) {
            continue;
        }
        return false;
    }
    if bytes.len() >= 2 && bytes[bytes.len() - 2] == b'=' && bytes[bytes.len() - 1] != b'=' {
        return false;
    }
    true
}

fn icon(value: Option<&Value>, path: &str, index_url: &Url) -> MarketResult<String> {
    let text = string_at(value, path)?;
    if text.starts_with("data:") {
        let valid_media = [
            "data:image/svg+xml;base64,",
            "data:image/png;base64,",
            "data:image/jpeg;base64,",
            "data:image/webp;base64,",
        ]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix));
        let Some(payload) = valid_media else {
            return fail(path, "must be a base64 SVG, PNG, JPEG, or WebP data URL");
        };
        if !valid_base64_payload(payload) {
            return fail(path, "must be a base64 SVG, PNG, JPEG, or WebP data URL");
        }
        let padding = if payload.ends_with("==") {
            2
        } else if payload.ends_with('=') {
            1
        } else {
            0
        };
        let bytes = payload.len() / 4 * 3 - padding;
        if bytes > MAX_INLINE_ICON_BYTES {
            return fail(
                path,
                format!(
                    "must not exceed {} KiB of decoded bytes",
                    MAX_INLINE_ICON_BYTES / 1024
                ),
            );
        }
        return Ok(text);
    }
    if index_url.scheme().starts_with("git+") && Url::parse(&text).is_err() {
        return fail(
            path,
            "Git indexes require an absolute HTTPS or inline icon URL",
        );
    }
    let resolved = match index_url.join(&text) {
        Ok(url) => url,
        Err(_) => return fail(path, "must be a URL reference"),
    };
    if resolved.scheme() != "https"
        && (!resolved.origin().is_tuple() || resolved.origin() != index_url.origin())
    {
        return fail(path, "must resolve to https or the index origin");
    }
    Ok(resolved.as_str().to_owned())
}

fn market_version(value: Option<&Value>, path: &str) -> MarketResult<MarketVersion> {
    let object = object_at(value, path)?;
    let version = string_at(object.get("version"), &format!("{path}.version"))?;
    if parse_exact(&version).is_none() {
        return fail(format!("{path}.version"), "must be an exact SemVer version");
    }
    let timestamp_value = object.get("publishTimestamp");
    let Some(timestamp) = timestamp_value.and_then(Value::as_f64) else {
        return fail(
            format!("{path}.publishTimestamp"),
            "must be an integer number of Unix seconds in [0, 10^11)",
        );
    };
    if timestamp.fract() != 0.0 || timestamp < 0.0 || timestamp >= MAX_PUBLISH_TIMESTAMP as f64 {
        return fail(
            format!("{path}.publishTimestamp"),
            "must be an integer number of Unix seconds in [0, 10^11)",
        );
    }
    let source = source(object.get("source"), &format!("{path}.source"))?;
    let engines = optional(object, "engines", path, engines)?.unwrap_or_default();
    Ok(MarketVersion {
        version,
        publish_timestamp: timestamp as u64,
        source,
        engines,
    })
}

fn versions(value: Option<&Value>, path: &str) -> MarketResult<Vec<MarketVersion>> {
    let Some(Value::Array(entries)) = value else {
        return fail(path, "must be a non-empty array");
    };
    if entries.is_empty() {
        return fail(path, "must be a non-empty array");
    }
    let mut seen = HashSet::new();
    let mut parsed = Vec::with_capacity(entries.len());
    for (position, member) in entries.iter().enumerate() {
        let at = format!("{path}[{position}]");
        let entry = market_version(Some(member), &at)?;
        if seen.contains(&entry.version) {
            return fail(
                format!("{at}.version"),
                format!("duplicates {}", entry.version),
            );
        }
        seen.insert(entry.version.clone());
        parsed.push(entry);
    }
    parsed.sort_by(|left, right| {
        compare_exact(
            &parse_exact(&right.version).expect("validated semver"),
            &parse_exact(&left.version).expect("validated semver"),
        )
    });
    Ok(parsed)
}

fn valid_package_name(name: &str) -> bool {
    if name.len() > PACKAGE_NAME_MAX_LENGTH || name.is_empty() {
        return false;
    }
    fn valid_part(part: &str) -> bool {
        let mut bytes = part.bytes();
        let Some(first) = bytes.next() else {
            return false;
        };
        (first.is_ascii_lowercase() || first.is_ascii_digit())
            && bytes.all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(byte, b'.' | b'_' | b'~' | b'-')
            })
    }
    if let Some(scoped) = name.strip_prefix('@') {
        let Some((scope, package)) = scoped.split_once('/') else {
            return false;
        };
        return valid_part(scope) && valid_part(package) && !package.contains('/');
    }
    valid_part(name) && !name.contains('/')
}

fn plugin(
    value: Option<&Value>,
    path: &str,
    index: &MarketIndexMetadata,
    index_url: &Url,
) -> MarketResult<MarketPlugin> {
    let object = object_at(value, path)?;
    let name = string_at(object.get("name"), &format!("{path}.name"))?;
    if !valid_package_name(&name) {
        return fail(format!("{path}.name"), "must be a valid npm package name");
    }
    let title = optional(object, "title", path, localized_text)?;
    let description = optional(object, "description", path, localized_text)?;
    let icon_url = optional(object, "icon", path, |member, at| {
        icon(member, at, index_url)
    })?;
    let author = optional(object, "author", path, string_at)?;
    let homepage = optional(object, "homepage", path, homepage_url)?;
    let repo = optional(object, "repository", path, repository)?;
    let metadata = plugin_metadata(object.get("metadata"), &format!("{path}.metadata"), index)?;
    let versions = versions(object.get("versions"), &format!("{path}.versions"))?;
    Ok(MarketPlugin {
        name,
        title,
        description,
        icon: icon_url,
        author,
        homepage,
        repository: repo,
        metadata,
        versions,
    })
}

/// Validate a parsed format-1 index. Members the format does not define are ignored and dropped.
pub fn parse_market_index(value: &Value, index_url: &str) -> MarketResult<MarketIndex> {
    let Ok(base) = Url::parse(index_url) else {
        let encoded =
            dsh_prelude::serde_json::to_string(index_url).unwrap_or_else(|_| "\"\"".into());
        return fail("$", format!("index URL {encoded} must be an absolute URL"));
    };
    let object = object_at(Some(value), "$")?;
    if !matches!(object.get("format"), Some(Value::Number(number)) if number.as_f64() == Some(1.0))
    {
        return fail("$.format", "must be 1");
    }
    let metadata = index_metadata(object.get("metadata"), "$.metadata")?;
    let Some(Value::Array(entries)) = object.get("plugins") else {
        return fail("$.plugins", "must be an array");
    };
    let mut names = HashSet::new();
    let mut plugins = Vec::with_capacity(entries.len());
    for (position, entry) in entries.iter().enumerate() {
        let at = format!("$.plugins[{position}]");
        let parsed = plugin(Some(entry), &at, &metadata, &base)?;
        if names.contains(&parsed.name) {
            return fail(format!("{at}.name"), format!("duplicates {}", parsed.name));
        }
        names.insert(parsed.name.clone());
        plugins.push(parsed);
    }
    let title = localized_text(object.get("title"), "$.title")?;
    let description = optional(object, "description", "$", localized_text)?;
    Ok(MarketIndex {
        format: 1,
        title,
        description,
        metadata,
        plugins,
    })
}

/// The two version fields needed to build an install target, equivalent to
/// TypeScript's `Pick<MarketVersion, "version" | "source">`.
pub trait MarketInstallVersionView {
    /// Exact SemVer version being installed.
    fn install_version(&self) -> &str;
    /// Install source of that exact version.
    fn install_source(&self) -> &MarketSource;
}

impl MarketInstallVersionView for MarketVersion {
    fn install_version(&self) -> &str {
        &self.version
    }

    fn install_source(&self) -> &MarketSource {
        &self.source
    }
}

/// A lightweight version/source pair accepted by [`market_install_target`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketInstallVersion {
    pub version: String,
    pub source: MarketSource,
}

impl MarketInstallVersionView for MarketInstallVersion {
    fn install_version(&self) -> &str {
        &self.version
    }

    fn install_source(&self) -> &MarketSource {
        &self.source
    }
}

/// Build the arguments that install one exact version.
pub fn market_install_target(
    name: &str,
    version: &(impl MarketInstallVersionView + ?Sized),
) -> MarketInstallTarget {
    match version.install_source() {
        MarketSource::Npm { registry } => MarketInstallTarget {
            spec: format!("{}@{}", name, version.install_version()),
            registry: registry.clone(),
        },
        MarketSource::Git { url, commit, path } => {
            let repository = if url.ends_with(".git") {
                url.clone()
            } else {
                format!("{url}.git")
            };
            let directory = path.as_ref().map_or("", |path| path.as_str());
            let path_parameter = if path.is_some() {
                format!("&path:/{directory}")
            } else {
                String::new()
            };
            MarketInstallTarget {
                spec: format!("git+{repository}#{commit}{path_parameter}"),
                registry: None,
            }
        }
    }
}
