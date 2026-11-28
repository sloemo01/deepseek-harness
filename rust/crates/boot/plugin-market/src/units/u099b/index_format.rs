//! Plugin market index format 1: JSON validation, relative icon resolution, and install arguments;
//! plus decoding and parse of a fetched index body.
//!
//! Ported from `packages/util/plugin-market-index/src/index.ts` and
//! `packages/boot/plugin-market/src/parse.ts`.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::LazyLock;

use dsh_prelude::serde_json::Value;
use regex::Regex;
use url::Url;

use crate::units::u099b::npmsemver;
use crate::units::u099b::types::{
    LocalizedText, MarketDeclaration, MarketEngines, MarketIndex, MarketIndexMetadata,
    MarketInstallTarget, MarketPlugin, MarketPluginMetadata, MarketRepository,
    MarketSortKeyDeclaration, MarketSource, MarketVersion, SortDirection,
};

/// An index that violates format 1; `path` is the JSON path of the offending value.
#[derive(Debug, Clone, PartialEq)]
pub struct MarketIndexError {
    /// JSON path of the offending value, such as `$.plugins[0].versions[1].version`.
    pub path: String,
    /// The violated rule.
    pub reason: String,
}

impl MarketIndexError {
    fn new(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            reason: reason.into(),
        }
    }
}

impl fmt::Display for MarketIndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.path, self.reason)
    }
}

impl std::error::Error for MarketIndexError {}

type Fail = MarketIndexError;

fn fail<T>(path: impl Into<String>, reason: impl Into<String>) -> Result<T, Fail> {
    Err(MarketIndexError::new(path, reason))
}

static LANGUAGE_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z]{2,8}(?:-[a-z0-9]{1,8})*$").unwrap());
static PACKAGE_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:@[a-z0-9][a-z0-9._~-]*/)?[a-z0-9][a-z0-9._~-]*$").unwrap());
const PACKAGE_NAME_MAX_LENGTH: usize = 214;
/// The SemVer 2.0.0 grammar for one exact version.
static SEMVER: LazyLock<Regex> = LazyLock::new(|| {
    let numeric = r"(?:0|[1-9]\d*)";
    let prerelease_part = format!(r"(?:{numeric}|\d*[a-zA-Z-][0-9a-zA-Z-]*)");
    Regex::new(&format!(
        r"^{numeric}\.{numeric}\.{numeric}(?:-{prerelease_part}(?:\.{prerelease_part})*)?(?:\+[0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*)?$"
    ))
    .unwrap()
});
static COMMIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{40}$").unwrap());
static PATH_SEGMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._@+-]+$").unwrap());
static DATA_ICON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^data:(?:image/svg\+xml|image/png|image/jpeg|image/webp);base64,([A-Za-z0-9+/]*={0,2})$",
    )
    .unwrap()
});
static BASE64: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$").unwrap()
});
/// Largest decoded payload of an inline `data:` icon, in bytes.
pub const MAX_INLINE_ICON_BYTES: usize = 32 * 1024;
const MAX_PUBLISH_TIMESTAMP: i64 = 100_000_000_000; // 1e11

fn string_at(value: &Value, path: &str) -> Result<String, Fail> {
    match value {
        Value::String(text) if text.trim() != "" => Ok(text.clone()),
        _ => fail(path, "must be a string with a non-whitespace character"),
    }
}

fn optional<T>(
    object: &dsh_prelude::serde_json::Map<String, Value>,
    key: &str,
    path: &str,
    read: impl Fn(&Value, &str) -> Result<T, Fail>,
) -> Result<Option<T>, Fail> {
    if object.contains_key(key) {
        Ok(Some(read(&object[key], &format!("{path}.{key}"))?))
    } else {
        Ok(None)
    }
}

fn localized_text(value: &Value, path: &str) -> Result<LocalizedText, Fail> {
    if let Value::String(_) = value {
        return Ok(LocalizedText::Plain(string_at(value, path)?));
    }
    let object = match value {
        Value::Object(object) => object,
        _ => return fail(path, "must be an object"),
    };
    let mut text = BTreeMap::new();
    for (language, member) in object {
        if !LANGUAGE_ID.is_match(language) {
            return fail(
                format!("{path}.{language}"),
                "must be keyed by a lowercase language id",
            );
        }
        text.insert(
            language.clone(),
            string_at(member, &format!("{path}.{language}"))?,
        );
    }
    if !text.contains_key("en") {
        return fail(path, "must contain en");
    }
    Ok(LocalizedText::Localized(text))
}

fn declarations<T>(
    value: &Value,
    path: &str,
    read: impl Fn(&dsh_prelude::serde_json::Map<String, Value>, &str) -> Result<T, Fail>,
) -> Result<BTreeMap<String, T>, Fail> {
    let object = match value {
        Value::Object(object) => object,
        _ => return fail(path, "must be an object"),
    };
    let mut result = BTreeMap::new();
    for (id, member) in object {
        if id.is_empty() {
            return fail(path, "must not declare an empty id");
        }
        let at = format!("{path}.{id}");
        let inner = match member {
            Value::Object(object) => object,
            _ => return fail(&at, "must be an object"),
        };
        result.insert(id.clone(), read(inner, &at)?);
    }
    Ok(result)
}

fn declaration(
    object: &dsh_prelude::serde_json::Map<String, Value>,
    path: &str,
) -> Result<MarketDeclaration, Fail> {
    Ok(MarketDeclaration {
        title: localized_text(
            object.get("title").unwrap_or(&Value::Null),
            &format!("{path}.title"),
        )?,
    })
}

fn sort_key_declaration(
    object: &dsh_prelude::serde_json::Map<String, Value>,
    path: &str,
) -> Result<MarketSortKeyDeclaration, Fail> {
    let order = match object.get("order").and_then(Value::as_str) {
        Some("asc") => SortDirection::Asc,
        Some("desc") => SortDirection::Desc,
        _ => return fail(format!("{path}.order"), "must be \"asc\" or \"desc\""),
    };
    Ok(MarketSortKeyDeclaration {
        title: localized_text(
            object.get("title").unwrap_or(&Value::Null),
            &format!("{path}.title"),
        )?,
        order,
    })
}

fn index_metadata(value: Option<&Value>, path: &str) -> Result<MarketIndexMetadata, Fail> {
    let empty = dsh_prelude::serde_json::Map::new();
    let object = match value {
        None => &empty,
        Some(Value::Object(object)) => object,
        Some(_) => return fail(path, "must be an object"),
    };
    Ok(MarketIndexMetadata {
        categories: optional(object, "categories", path, |member, at| {
            declarations(member, at, declaration)
        })?
        .unwrap_or_default(),
        labels: optional(object, "labels", path, |member, at| {
            declarations(member, at, declaration)
        })?
        .unwrap_or_default(),
        sort_keys: optional(object, "sortKeys", path, |member, at| {
            declarations(member, at, sort_key_declaration)
        })?
        .unwrap_or_default(),
    })
}

fn declared_id(value: &Value, path: &str, declared_ids: &HashSet<String>) -> Result<String, Fail> {
    let id = string_at(value, path)?;
    if !declared_ids.contains(&id) {
        return fail(
            path,
            format!(
                "references undeclared id {}",
                dsh_prelude::serde_json::to_string(&id).unwrap_or_default()
            ),
        );
    }
    Ok(id)
}

fn plugin_metadata(
    value: Option<&Value>,
    path: &str,
    index: &MarketIndexMetadata,
) -> Result<MarketPluginMetadata, Fail> {
    let empty = dsh_prelude::serde_json::Map::new();
    let object = match value {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(object)) => object,
        Some(_) => return fail(path, "must be an object"),
    };
    // `null` fields normalize like absent fields.
    let field = |key: &str| -> Option<&Value> {
        match object.get(key) {
            None | Some(Value::Null) => None,
            Some(value) => Some(value),
        }
    };
    let category_ids: HashSet<String> = index.categories.keys().cloned().collect();
    let label_ids: HashSet<String> = index.labels.keys().cloned().collect();
    let sort_key_ids: HashSet<String> = index.sort_keys.keys().cloned().collect();

    let category = match field("category") {
        None => None,
        Some(member) => Some(declared_id(
            member,
            &format!("{path}.category"),
            &category_ids,
        )?),
    };
    let keywords = match field("keywords") {
        None => Vec::new(),
        Some(member) => {
            let at = format!("{path}.keywords");
            let array = match member {
                Value::Array(array) => array,
                _ => return fail(&at, "must be an array"),
            };
            let mut result = Vec::new();
            for (position, keyword) in array.iter().enumerate() {
                match keyword {
                    Value::String(text) => result.push(text.clone()),
                    _ => return fail(format!("{at}[{position}]"), "must be a string"),
                }
            }
            result
        }
    };
    let labels = match field("labels") {
        None => Vec::new(),
        Some(member) => {
            let at = format!("{path}.labels");
            let array = match member {
                Value::Array(array) => array,
                _ => return fail(&at, "must be an array"),
            };
            let mut ids = Vec::new();
            for (position, label) in array.iter().enumerate() {
                ids.push(declared_id(
                    label,
                    &format!("{at}[{position}]"),
                    &label_ids,
                )?);
            }
            if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
                return fail(&at, "must not repeat a label");
            }
            ids
        }
    };
    let sort_keys = match field("sortKeys") {
        None => BTreeMap::new(),
        Some(member) => {
            let at = format!("{path}.sortKeys");
            let entries = match member {
                Value::Object(object) => object,
                _ => return fail(&at, "must be an object"),
            };
            let mut values = BTreeMap::new();
            for (id, sort_value) in entries {
                declared_id(
                    &Value::String(id.clone()),
                    &format!("{at}.{id}"),
                    &sort_key_ids,
                )?;
                if sort_value.is_null() {
                    continue;
                }
                match sort_value.as_f64() {
                    Some(number) if number.is_finite() => {
                        values.insert(id.clone(), number);
                    }
                    _ => return fail(format!("{at}.{id}"), "must be a finite number"),
                }
            }
            values
        }
    };
    Ok(MarketPluginMetadata {
        category,
        keywords,
        labels,
        sort_keys,
    })
}

fn http_url(value: &Value, path: &str, protocols: &[&str]) -> Result<Url, Fail> {
    let text = string_at(value, path)?;
    let url = match Url::parse(&text) {
        Ok(url) => url,
        Err(_) => return fail(path, "must be an absolute URL"),
    };
    if !protocols.contains(&url.scheme()) {
        let joined = protocols.join(" or ");
        return fail(path, format!("must use {joined}"));
    }
    if url.username() != "" || url.password().is_some() {
        return fail(path, "must not contain credentials");
    }
    if url.as_str().contains('?') || url.as_str().contains('#') {
        return fail(path, "must not contain a query or fragment");
    }
    Ok(url)
}

/// An absolute http(s) URL; fragments and queries are kept for homepages.
fn homepage_url(value: &Value, path: &str) -> Result<String, Fail> {
    let text = string_at(value, path)?;
    let url = match Url::parse(&text) {
        Ok(url) => url,
        Err(_) => return fail(path, "must be an absolute URL"),
    };
    if url.scheme() != "https" && url.scheme() != "http" {
        return fail(path, "must use https: or http:");
    }
    Ok(url.to_string())
}

fn git_url(value: &Value, path: &str) -> Result<String, Fail> {
    let url = http_url(value, path, &["https"])?;
    if url.as_str() != string_at(value, path)? {
        return fail(path, "must be a canonical URL");
    }
    static TWO_SEGMENTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:/[^/]+){2,}$").unwrap());
    if !TWO_SEGMENTS.is_match(url.path()) {
        return fail(
            path,
            "must name a repository with at least two path segments",
        );
    }
    static TARBALL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\.(?:tgz|tar\.gz)$").unwrap());
    if TARBALL.is_match(url.path()) {
        return fail(path, "must name a repository, not a tarball");
    }
    Ok(url.to_string())
}

fn package_path(value: &Value, path: &str) -> Result<String, Fail> {
    let text = string_at(value, path)?;
    if text
        .split('/')
        .any(|segment| segment == "." || segment == ".." || !PATH_SEGMENT.is_match(segment))
    {
        return fail(
            path,
            "must be a relative directory of letters, digits, and ._@+- segments without . or ..",
        );
    }
    Ok(text)
}

fn repository(value: &Value, path: &str) -> Result<MarketRepository, Fail> {
    let object = match value {
        Value::Object(object) => object,
        _ => return fail(path, "must be an object"),
    };
    let url = http_url(
        object.get("url").unwrap_or(&Value::Null),
        &format!("{path}.url"),
        &["https", "http"],
    )?
    .to_string();
    let directory = optional(object, "directory", path, package_path)?;
    Ok(MarketRepository { url, directory })
}

fn source(value: &Value, path: &str) -> Result<MarketSource, Fail> {
    let object = match value {
        Value::Object(object) => object,
        _ => return fail(path, "must be an object"),
    };
    match object.get("type").and_then(Value::as_str) {
        Some("npm") => {
            let registry = optional(object, "registry", path, |member, at| {
                http_url(member, at, &["https", "http"]).map(|url| url.to_string())
            })?;
            Ok(MarketSource::Npm { registry })
        }
        Some("git") => {
            let commit = string_at(
                object.get("commit").unwrap_or(&Value::Null),
                &format!("{path}.commit"),
            )?;
            if !COMMIT.is_match(&commit) {
                return fail(
                    format!("{path}.commit"),
                    "must be a lowercase 40-hex-digit commit SHA",
                );
            }
            let url = git_url(
                object.get("url").unwrap_or(&Value::Null),
                &format!("{path}.url"),
            )?;
            let package_dir = optional(object, "path", path, package_path)?;
            Ok(MarketSource::Git {
                url,
                commit,
                path: package_dir,
            })
        }
        _ => fail(format!("{path}.type"), "must be \"npm\" or \"git\""),
    }
}

fn engines(value: &Value, path: &str) -> Result<MarketEngines, Fail> {
    let object = match value {
        Value::Object(object) => object,
        _ => return fail(path, "must be an object"),
    };
    let dsh = optional(object, "dsh", path, |member, at| {
        let range = string_at(member, at)?;
        if range.starts_with("workspace:") {
            return fail(at, "must not be a workspace: range");
        }
        if !npmsemver::valid_npm_range(&range) {
            return fail(at, "must be a SemVer range");
        }
        Ok(range)
    })?;
    Ok(MarketEngines { dsh })
}

fn icon(value: &Value, path: &str, index_url: &Url) -> Result<String, Fail> {
    let text = string_at(value, path)?;
    if text.starts_with("data:") {
        let payload = DATA_ICON
            .captures(&text)
            .and_then(|captures| captures.get(1))
            .map(|m| m.as_str());
        match payload {
            Some(payload) if !payload.is_empty() && BASE64.is_match(payload) => {
                let bytes = payload.len() / 4 * 3
                    - if payload.ends_with("==") {
                        2
                    } else if payload.ends_with('=') {
                        1
                    } else {
                        0
                    };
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
            _ => return fail(path, "must be a base64 SVG, PNG, JPEG, or WebP data URL"),
        }
    }
    if index_url.scheme().starts_with("git+") && Url::parse(&text).is_err() {
        return fail(
            path,
            "Git indexes require an absolute HTTPS or inline icon URL",
        );
    }
    let resolved = match index_url.join(&text) {
        Ok(resolved) => resolved,
        Err(_) => return fail(path, "must be a URL reference"),
    };
    // url crate: opaque/non-special schemes have no host. `origin` equivalence approximation:
    // scheme://host[:port] serialization.
    let same_origin =
        url_origin(&resolved) == url_origin(index_url) && url_origin(index_url) != "null";
    if resolved.scheme() != "https" && !same_origin {
        return fail(path, "must resolve to https or the index origin");
    }
    Ok(resolved.to_string())
}

/// Serialize the tuple origin of a URL, or `null` when it has none.
fn url_origin(url: &Url) -> String {
    match (url.host_str(), url.port()) {
        (Some(host), Some(port)) => format!("{}://{host}:{port}", url.scheme()),
        (Some(host), None) => format!("{}://{host}", url.scheme()),
        (None, _) => "null".to_string(),
    }
}

fn market_version(value: &Value, path: &str) -> Result<MarketVersion, Fail> {
    let object = match value {
        Value::Object(object) => object,
        _ => return fail(path, "must be an object"),
    };
    let version = string_at(
        object.get("version").unwrap_or(&Value::Null),
        &format!("{path}.version"),
    )?;
    if !SEMVER.is_match(&version) {
        return fail(format!("{path}.version"), "must be an exact SemVer version");
    }
    let publish = object.get("publishTimestamp");
    let timestamp = match publish.and_then(Value::as_f64) {
        // Number.isInteger accepts integral doubles such as `1.0`.
        Some(number)
            if number.fract() == 0.0 && number >= 0.0 && number < MAX_PUBLISH_TIMESTAMP as f64 =>
        {
            number as i64
        }
        _ => {
            return fail(
                format!("{path}.publishTimestamp"),
                "must be an integer number of Unix seconds in [0, 10^11)",
            );
        }
    };
    Ok(MarketVersion {
        version,
        publish_timestamp: timestamp,
        source: source(
            object.get("source").unwrap_or(&Value::Null),
            &format!("{path}.source"),
        )?,
        engines: optional(object, "engines", path, engines)?.unwrap_or_default(),
    })
}

fn versions(value: &Value, path: &str) -> Result<Vec<MarketVersion>, Fail> {
    let array = match value {
        Value::Array(array) if !array.is_empty() => array,
        _ => return fail(path, "must be a non-empty array"),
    };
    let mut seen = HashSet::new();
    let mut parsed = Vec::new();
    for (position, member) in array.iter().enumerate() {
        let at = format!("{path}[{position}]");
        let entry = market_version(member, &at)?;
        if seen.contains(&entry.version) {
            return fail(
                format!("{at}.version"),
                format!("duplicates {}", entry.version),
            );
        }
        seen.insert(entry.version.clone());
        parsed.push(entry);
    }
    parsed.sort_by(|left, right| npmsemver::rcompare(&left.version, &right.version));
    Ok(parsed)
}

fn plugin(
    value: &Value,
    path: &str,
    index: &MarketIndexMetadata,
    index_url: &Url,
) -> Result<MarketPlugin, Fail> {
    let object = match value {
        Value::Object(object) => object,
        _ => return fail(path, "must be an object"),
    };
    let name = string_at(
        object.get("name").unwrap_or(&Value::Null),
        &format!("{path}.name"),
    )?;
    if name.chars().count() > PACKAGE_NAME_MAX_LENGTH || !PACKAGE_NAME.is_match(&name) {
        return fail(format!("{path}.name"), "must be a valid npm package name");
    }
    let title = optional(object, "title", path, localized_text)?;
    let description = optional(object, "description", path, localized_text)?;
    let icon_url = optional(object, "icon", path, |member, at| {
        icon(member, at, index_url)
    })?;
    let author = optional(object, "author", path, string_at)?;
    let homepage = optional(object, "homepage", path, homepage_url)?;
    let repository = optional(object, "repository", path, repository)?;
    Ok(MarketPlugin {
        name,
        title,
        description,
        icon: icon_url,
        author,
        homepage,
        repository,
        metadata: plugin_metadata(object.get("metadata"), &format!("{path}.metadata"), index)?,
        versions: versions(
            object.get("versions").unwrap_or(&Value::Null),
            &format!("{path}.versions"),
        )?,
    })
}

/// Validate a parsed format-1 index. Members the format does not define are ignored and dropped.
///
/// Null plugin metadata fields normalize like absent fields; null sort values are omitted, while
/// zero is retained.
pub fn parse_market_index(value: &Value, index_url: &str) -> Result<MarketIndex, MarketIndexError> {
    let base = match Url::parse(index_url) {
        Ok(url) => url,
        Err(_) => {
            return fail(
                "$",
                format!(
                    "index URL {} must be an absolute URL",
                    dsh_prelude::serde_json::to_string(index_url).unwrap_or_default()
                ),
            );
        }
    };
    let object = match value {
        Value::Object(object) => object,
        _ => return fail("$", "must be an object"),
    };
    if object.get("format") != Some(&Value::from(1)) {
        return fail("$.format", "must be 1");
    }
    let metadata = index_metadata(object.get("metadata"), "$.metadata")?;
    let entries = match object.get("plugins") {
        Some(Value::Array(array)) => array,
        _ => return fail("$.plugins", "must be an array"),
    };
    let mut names = HashSet::new();
    let mut plugins = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        let parsed = plugin(entry, &format!("$.plugins[{position}]"), &metadata, &base)?;
        if names.contains(&parsed.name) {
            return fail(
                format!("$.plugins[{position}].name"),
                format!("duplicates {}", parsed.name),
            );
        }
        names.insert(parsed.name.clone());
        plugins.push(parsed);
    }
    let title = localized_text(object.get("title").unwrap_or(&Value::Null), "$.title")?;
    let description = optional(object, "description", "$", localized_text)?;
    Ok(MarketIndex {
        format: 1,
        title,
        description,
        metadata,
        plugins,
    })
}

/// Build the arguments that install one exact version.
pub fn market_install_target(
    name: &str,
    version: &str,
    source: &MarketSource,
) -> MarketInstallTarget {
    match source {
        MarketSource::Npm { registry } => MarketInstallTarget {
            spec: format!("{name}@{version}"),
            registry: registry.clone(),
        },
        MarketSource::Git { url, commit, path } => {
            let repository = if url.ends_with(".git") {
                url.clone()
            } else {
                format!("{url}.git")
            };
            let suffix = match path {
                None => String::new(),
                Some(path) => format!("&path:/{path}"),
            };
            MarketInstallTarget {
                spec: format!("git+{repository}#{commit}{suffix}"),
                registry: None,
            }
        }
    }
}

/// A validated index, or the JSON path, rule, and diagnostic of the first violation.
pub enum IndexParseResult {
    /// The validated index.
    Ok(Box<MarketIndex>),
    /// The first violation; `$` covers UTF-8 and JSON errors.
    Violation {
        /// JSON path of the offending value.
        path: String,
        /// The violated rule.
        reason: String,
        /// `path` and `reason` as one message.
        message: String,
    },
}

/// Decode a body as strict UTF-8, parse it as JSON, and validate it as format 1.
pub fn parse_index_body(body: &[u8], url: &str) -> IndexParseResult {
    let text = match std::str::from_utf8(body) {
        Ok(text) => text,
        Err(_) => {
            return IndexParseResult::Violation {
                path: "$".into(),
                reason: "must be UTF-8".into(),
                message: "must be UTF-8".into(),
            };
        }
    };
    let value: Value = match dsh_prelude::serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => {
            let reason = format!("must be JSON: {error}");
            return IndexParseResult::Violation {
                path: "$".into(),
                reason: reason.clone(),
                message: reason,
            };
        }
    };
    match parse_market_index(&value, url) {
        Ok(index) => IndexParseResult::Ok(Box::new(index)),
        Err(error) => {
            let message = error.to_string();
            IndexParseResult::Violation {
                path: error.path,
                reason: error.reason.clone(),
                message,
            }
        }
    }
}
