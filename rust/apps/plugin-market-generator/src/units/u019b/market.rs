//! Format-1 plugin market validation needed by the generator.
//!
//! The authoritative TypeScript validator lives in `dsh-plugin-market-index`.
//! This module mirrors its rules for generator-produced and cached records;
//! integration with the separately owned Rust index crate is intentionally not
//! required inside this migration unit.

use dsh_prelude::anyhow::{Result, anyhow};
use semver::Version;
use serde_json::Value;
use url::Url;

pub const MAX_INLINE_ICON_BYTES: usize = 32 * 1024;
const PACKAGE_NAME_MAX_LENGTH: usize = 214;
const MAX_PUBLISH_TIMESTAMP: u64 = 100_000_000_000;

fn fail(path: &str, reason: impl std::fmt::Display) -> anyhow::Error {
    anyhow!("{path} {reason}")
}

fn object_at<'a>(value: &'a Value, path: &str) -> Result<&'a serde_json::Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| fail(path, "must be an object"))
}

fn string_at<'a>(value: &'a Value, path: &str) -> Result<&'a str> {
    value
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| fail(path, "must be a string with a non-whitespace character"))
}

fn localized_text(value: &Value, path: &str) -> Result<()> {
    if value.is_string() {
        string_at(value, path)?;
        return Ok(());
    }
    let object = object_at(value, path)?;
    let language_id = regex::Regex::new(r"^[a-z]{2,8}(?:-[a-z0-9]{1,8})*$").unwrap();
    for (language, member) in object {
        if !language_id.is_match(language) {
            return Err(fail(
                &format!("{path}.{language}"),
                "must be keyed by a lowercase language id",
            ));
        }
        string_at(member, &format!("{path}.{language}"))?;
    }
    if !object.contains_key("en") {
        return Err(fail(path, "must contain en"));
    }
    Ok(())
}

fn declarations(value: Option<&Value>, path: &str, sort_keys: bool) -> Result<()> {
    let Some(value) = value else { return Ok(()) };
    for (id, member) in object_at(value, path)? {
        if id.is_empty() {
            return Err(fail(path, "must not declare an empty id"));
        }
        let at = format!("{path}.{id}");
        let object = object_at(member, &at)?;
        localized_text(
            object.get("title").unwrap_or(&Value::Null),
            &format!("{at}.title"),
        )?;
        if sort_keys {
            match object.get("order").and_then(Value::as_str) {
                Some("asc" | "desc") => {}
                _ => return Err(fail(&format!("{at}.order"), "must be \"asc\" or \"desc\"")),
            }
        }
    }
    Ok(())
}

fn metadata_ids(
    value: Option<&Value>,
    path: &str,
) -> Result<(Vec<String>, Vec<String>, Vec<String>)> {
    let mut categories = Vec::new();
    let mut labels = Vec::new();
    let mut sort_keys = Vec::new();
    if let Some(value) = value {
        let object = object_at(value, path)?;
        if let Some(member) = object.get("categories") {
            declarations(Some(member), &format!("{path}.categories"), false)?;
            categories.extend(
                member
                    .as_object()
                    .map(|items| items.keys().cloned().collect::<Vec<_>>())
                    .unwrap_or_default(),
            );
        }
        if let Some(member) = object.get("labels") {
            declarations(Some(member), &format!("{path}.labels"), false)?;
            labels.extend(
                member
                    .as_object()
                    .map(|items| items.keys().cloned().collect::<Vec<_>>())
                    .unwrap_or_default(),
            );
        }
        if let Some(member) = object.get("sortKeys") {
            declarations(Some(member), &format!("{path}.sortKeys"), true)?;
            sort_keys.extend(
                member
                    .as_object()
                    .map(|items| items.keys().cloned().collect::<Vec<_>>())
                    .unwrap_or_default(),
            );
        }
    }
    Ok((categories, labels, sort_keys))
}

fn declared_id(value: &Value, path: &str, declared: &[String]) -> Result<()> {
    let id = string_at(value, path)?;
    if !declared.iter().any(|known| known == id) {
        return Err(fail(
            path,
            format!("references undeclared id {}", serde_json::to_string(id)?),
        ));
    }
    Ok(())
}

fn plugin_metadata(
    value: Option<&Value>,
    path: &str,
    categories: &[String],
    labels_declared: &[String],
    sort_declared: &[String],
) -> Result<()> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(());
    };
    let object = object_at(value, path)?;
    if let Some(category) = object.get("category").filter(|value| !value.is_null()) {
        declared_id(category, &format!("{path}.category"), categories)?;
    }
    if let Some(keywords) = object.get("keywords").filter(|value| !value.is_null()) {
        let at = format!("{path}.keywords");
        let Some(items) = keywords.as_array() else {
            return Err(fail(&at, "must be an array"));
        };
        for (position, keyword) in items.iter().enumerate() {
            if !keyword.is_string() {
                return Err(fail(&format!("{at}[{position}]"), "must be a string"));
            }
        }
    }
    if let Some(labels) = object.get("labels").filter(|value| !value.is_null()) {
        let at = format!("{path}.labels");
        let Some(items) = labels.as_array() else {
            return Err(fail(&at, "must be an array"));
        };
        let mut seen = std::collections::BTreeSet::new();
        for (position, label) in items.iter().enumerate() {
            declared_id(label, &format!("{at}[{position}]"), labels_declared)?;
            if !seen.insert(label.as_str().unwrap_or_default().to_owned()) {
                return Err(fail(&at, "must not repeat a label"));
            }
        }
    }
    if let Some(sort_keys) = object.get("sortKeys").filter(|value| !value.is_null()) {
        let at = format!("{path}.sortKeys");
        for (id, sort_value) in object_at(sort_keys, &at)? {
            declared_id(
                &Value::String(id.clone()),
                &format!("{at}.{id}"),
                sort_declared,
            )?;
            if sort_value.is_null() {
                continue;
            }
            if !sort_value.is_number()
                || sort_value.as_f64().is_none_or(|number| !number.is_finite())
            {
                return Err(fail(&format!("{at}.{id}"), "must be a finite number"));
            }
        }
    }
    Ok(())
}

fn http_url(value: &Value, path: &str, protocols: &[&str]) -> Result<Url> {
    let text = string_at(value, path)?;
    let url = Url::parse(text).map_err(|_| fail(path, "must be an absolute URL"))?;
    if !protocols.contains(&url.scheme()) {
        return Err(fail(
            path,
            format!(
                "must use {}",
                protocols
                    .iter()
                    .map(|protocol| format!("{protocol}:"))
                    .collect::<Vec<_>>()
                    .join(" or ")
            ),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(fail(path, "must not contain credentials"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(fail(path, "must not contain a query or fragment"));
    }
    Ok(url)
}

fn git_url(value: &Value, path: &str) -> Result<()> {
    let text = string_at(value, path)?;
    let url = http_url(value, path, &["https"])?;
    if url.as_str() != text {
        return Err(fail(path, "must be a canonical URL"));
    }
    if !regex::Regex::new(r"^(?:/[^/]+){2,}$")
        .unwrap()
        .is_match(url.path())
    {
        return Err(fail(
            path,
            "must name a repository with at least two path segments",
        ));
    }
    if regex::Regex::new(r"(?i)\.(?:tgz|tar\.gz)$")
        .unwrap()
        .is_match(url.path())
    {
        return Err(fail(path, "must name a repository, not a tarball"));
    }
    Ok(())
}

fn package_path(value: &Value, path: &str) -> Result<()> {
    let text = string_at(value, path)?;
    let valid = regex::Regex::new(r"^[A-Za-z0-9._@+-]+$").unwrap();
    if text
        .split('/')
        .any(|segment| segment == "." || segment == ".." || !valid.is_match(segment))
    {
        return Err(fail(
            path,
            "must be a relative directory of letters, digits, and ._@+- segments without . or ..",
        ));
    }
    Ok(())
}

fn repository(value: &Value, path: &str) -> Result<()> {
    let object = object_at(value, path)?;
    http_url(
        object.get("url").unwrap_or(&Value::Null),
        &format!("{path}.url"),
        &["https", "http"],
    )?;
    if let Some(directory) = object.get("directory") {
        package_path(directory, &format!("{path}.directory"))?;
    }
    Ok(())
}

pub(crate) fn valid_semver_range(range: &str) -> bool {
    !range.is_empty()
        && !range.starts_with("workspace:")
        && super::packages::range_alternatives(range).is_ok()
}

fn source(value: &Value, path: &str) -> Result<()> {
    let object = object_at(value, path)?;
    match object.get("type").and_then(Value::as_str) {
        Some("npm") => {
            if let Some(registry) = object.get("registry") {
                http_url(registry, &format!("{path}.registry"), &["https", "http"])?;
            }
            Ok(())
        }
        Some("git") => {
            let commit = string_at(
                object.get("commit").unwrap_or(&Value::Null),
                &format!("{path}.commit"),
            )?;
            if !regex::Regex::new(r"^[0-9a-f]{40}$")
                .unwrap()
                .is_match(commit)
            {
                return Err(fail(
                    &format!("{path}.commit"),
                    "must be a lowercase 40-hex-digit commit SHA",
                ));
            }
            git_url(
                object.get("url").unwrap_or(&Value::Null),
                &format!("{path}.url"),
            )?;
            if let Some(path_value) = object.get("path") {
                package_path(path_value, &format!("{path}.path"))?;
            }
            Ok(())
        }
        _ => Err(fail(&format!("{path}.type"), "must be \"npm\" or \"git\"")),
    }
}

fn engines(value: &Value, path: &str) -> Result<()> {
    let object = object_at(value, path)?;
    if let Some(dsh) = object.get("dsh") {
        let at = format!("{path}.dsh");
        let range = string_at(dsh, &at)?;
        if range.starts_with("workspace:") {
            return Err(fail(&at, "must not be a workspace: range"));
        }
        if !valid_semver_range(range) {
            return Err(fail(&at, "must be a SemVer range"));
        }
    }
    Ok(())
}

fn icon(value: &Value, path: &str, index_url: &Url) -> Result<()> {
    let text = string_at(value, path)?;
    if text.starts_with("data:") {
        let re = regex::Regex::new(r"^data:(?:image/svg\+xml|image/png|image/jpeg|image/webp);base64,([A-Za-z0-9+/]*={0,2})$").unwrap();
        let payload = re
            .captures(text)
            .and_then(|captures| captures.get(1))
            .map(|capture| capture.as_str());
        let base64 =
            regex::Regex::new(r"^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$")
                .unwrap();
        let Some(payload) =
            payload.filter(|payload| !payload.is_empty() && base64.is_match(payload))
        else {
            return Err(fail(
                path,
                "must be a base64 SVG, PNG, JPEG, or WebP data URL",
            ));
        };
        let padding = if payload.ends_with("==") {
            2
        } else if payload.ends_with('=') {
            1
        } else {
            0
        };
        let bytes = payload.len() / 4 * 3 - padding;
        if bytes > MAX_INLINE_ICON_BYTES {
            return Err(fail(
                path,
                format!(
                    "must not exceed {} KiB of decoded bytes",
                    MAX_INLINE_ICON_BYTES / 1024
                ),
            ));
        }
        return Ok(());
    }
    let resolved = index_url
        .join(text)
        .map_err(|_| fail(path, "must be a URL reference"))?;
    if resolved.scheme() != "https" && resolved.origin() != index_url.origin() {
        return Err(fail(path, "must resolve to https or the index origin"));
    }
    Ok(())
}

fn version(value: &Value, path: &str) -> Result<String> {
    let object = object_at(value, path)?;
    let version = string_at(
        object.get("version").unwrap_or(&Value::Null),
        &format!("{path}.version"),
    )?;
    if Version::parse(version).is_err() {
        return Err(fail(
            &format!("{path}.version"),
            "must be an exact SemVer version",
        ));
    }
    let timestamp = object.get("publishTimestamp").unwrap_or(&Value::Null);
    let valid = timestamp
        .as_u64()
        .is_some_and(|number| number < MAX_PUBLISH_TIMESTAMP)
        && timestamp.as_i64().is_none_or(|number| number >= 0)
        && timestamp
            .as_f64()
            .is_some_and(|number| number.fract() == 0.0);
    if !valid {
        return Err(fail(
            &format!("{path}.publishTimestamp"),
            "must be an integer number of Unix seconds in [0, 10^11)",
        ));
    }
    source(
        object.get("source").unwrap_or(&Value::Null),
        &format!("{path}.source"),
    )?;
    if let Some(engines_value) = object.get("engines") {
        engines(engines_value, &format!("{path}.engines"))?;
    }
    Ok(version.to_owned())
}

fn versions(value: &Value, path: &str) -> Result<()> {
    let Some(items) = value.as_array().filter(|items| !items.is_empty()) else {
        return Err(fail(path, "must be a non-empty array"));
    };
    let mut seen = std::collections::BTreeSet::new();
    for (position, member) in items.iter().enumerate() {
        let at = format!("{path}[{position}]");
        let version = version(member, &at)?;
        if !seen.insert(version.clone()) {
            return Err(fail(
                &format!("{at}.version"),
                format!("duplicates {version}"),
            ));
        }
    }
    Ok(())
}

fn plugin(
    value: &Value,
    path: &str,
    categories: &[String],
    labels: &[String],
    sort_keys: &[String],
    index_url: &Url,
) -> Result<String> {
    let object = object_at(value, path)?;
    let name = string_at(
        object.get("name").unwrap_or(&Value::Null),
        &format!("{path}.name"),
    )?;
    let package_name =
        regex::Regex::new(r"^(?:@[a-z0-9][a-z0-9._~-]*/)?[a-z0-9][a-z0-9._~-]*$").unwrap();
    if name.len() > PACKAGE_NAME_MAX_LENGTH || !package_name.is_match(name) {
        return Err(fail(
            &format!("{path}.name"),
            "must be a valid npm package name",
        ));
    }
    if let Some(title) = object.get("title") {
        localized_text(title, &format!("{path}.title"))?;
    }
    if let Some(description) = object.get("description") {
        localized_text(description, &format!("{path}.description"))?;
    }
    if let Some(icon_value) = object.get("icon") {
        icon(icon_value, &format!("{path}.icon"), index_url)?;
    }
    if let Some(author) = object.get("author") {
        string_at(author, &format!("{path}.author"))?;
    }
    if let Some(homepage) = object.get("homepage") {
        let at = format!("{path}.homepage");
        let text = string_at(homepage, &at)?;
        let parsed = Url::parse(text).map_err(|_| fail(&at, "must be an absolute URL"))?;
        if !matches!(parsed.scheme(), "https" | "http") {
            return Err(fail(&at, "must use https: or http:"));
        }
    }
    if let Some(repository_value) = object.get("repository") {
        repository(repository_value, &format!("{path}.repository"))?;
    }
    plugin_metadata(
        object.get("metadata"),
        &format!("{path}.metadata"),
        categories,
        labels,
        sort_keys,
    )?;
    versions(
        object.get("versions").unwrap_or(&Value::Null),
        &format!("{path}.versions"),
    )?;
    Ok(name.to_owned())
}

/// Validate a parsed format-1 index. The generator uses this for the final
/// document and for cached records before trusting them.
pub fn validate_market_index(value: &Value, index_url: &str) -> Result<()> {
    let base = Url::parse(index_url).map_err(|_| {
        fail(
            "$",
            format!(
                "index URL {} must be an absolute URL",
                serde_json::to_string(index_url).unwrap_or_default()
            ),
        )
    })?;
    let object = object_at(value, "$")?;
    if object.get("format") != Some(&Value::from(1)) {
        return Err(fail("$.format", "must be 1"));
    }
    let (categories, labels, sort_keys) = metadata_ids(object.get("metadata"), "$.metadata")?;
    let Some(plugins) = object.get("plugins").and_then(Value::as_array) else {
        return Err(fail("$.plugins", "must be an array"));
    };
    let mut names = std::collections::BTreeSet::new();
    for (position, entry) in plugins.iter().enumerate() {
        let name = plugin(
            entry,
            &format!("$.plugins[{position}]"),
            &categories,
            &labels,
            &sort_keys,
            &base,
        )?;
        if !names.insert(name.clone()) {
            return Err(fail(
                &format!("$.plugins[{position}].name"),
                format!("duplicates {name}"),
            ));
        }
    }
    localized_text(object.get("title").unwrap_or(&Value::Null), "$.title")?;
    if let Some(description) = object.get("description") {
        localized_text(description, "$.description")?;
    }
    Ok(())
}

/// Validate only a plugin array inside a minimal format-1 index, mirroring the
/// generator's cache admissibility checks.
pub fn validate_plugins(plugins: &Value) -> Result<()> {
    validate_market_index(
        &serde_json::json!({"format":1,"title":"check","plugins":plugins}),
        "https://index.invalid/index.json",
    )
}

/// Validate one plugin-shaped source line without exposing parser internals.
pub fn validate_placeholder_plugin(name: &str, source: Value) -> Result<()> {
    validate_market_index(
        &serde_json::json!({
            "format":1,
            "title":"check",
            "plugins":[{"name":name,"versions":[{"version":"0.0.0","publishTimestamp":0,"source":source}]}]
        }),
        "https://index.invalid/",
    )
}
