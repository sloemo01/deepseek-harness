//! Package display metadata extraction without evaluating package code.

use std::collections::BTreeMap;

use base64::Engine as _;
use dsh_prelude::anyhow::Result;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use url::Url;

use super::{files::PackageFiles, packages::Manifest};

/// Name pattern of generated content-addressed icon files.
pub fn generated_icon(name: &str) -> bool {
    regex::Regex::new(r"^[0-9a-f]{16}\.(?:svg|png|jpg|jpeg|webp)$")
        .unwrap()
        .is_match(name)
}

const MAX_ICON_BYTES: usize = 256 * 1024;

/// An icon too large to inline.
#[derive(Clone, Debug)]
pub struct IconFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// Result of display metadata extraction.
pub struct DisplayMetadata {
    pub display: Map<String, Value>,
    pub icon_file: Option<IconFile>,
}

fn text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

fn is_subpath_key(key: &str) -> bool {
    key == "." || key.starts_with("./")
}

fn resolve_target(target: &Value) -> Option<String> {
    match target {
        Value::String(target) => Some(target.clone()),
        Value::Array(items) => items.iter().find_map(resolve_target),
        Value::Object(conditions) => {
            // resolve.exports walks condition keys in object order and accepts
            // the import, node, and default conditions active for this use.
            for (condition, nested) in conditions {
                if matches!(condition.as_str(), "import" | "node" | "default")
                    && let Some(found) = resolve_target(nested)
                {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn apply_pattern_capture(target: String, captured: Option<&str>) -> Option<String> {
    let Some(captured) = captured else {
        return (!target.contains('*')).then_some(target);
    };
    if target.contains('*') {
        Some(target.replace('*', captured))
    } else if target.ends_with('/') {
        Some(format!("{target}{captured}"))
    } else {
        Some(target)
    }
}

fn resolve_export_entry(exports: &Value, subpath: &str) -> Option<String> {
    match exports {
        Value::String(_) | Value::Array(_) => {
            if subpath == "." {
                resolve_target(exports)
            } else {
                None
            }
        }
        Value::Object(object) => {
            let has_subpaths = object.keys().any(|key| is_subpath_key(key));
            if !has_subpaths {
                return if subpath == "." {
                    resolve_target(exports)
                } else {
                    None
                };
            }
            // An exact entry is decisive, including a null or unresolvable one.
            if object.contains_key(subpath) {
                return object.get(subpath).and_then(resolve_target);
            }
            // Pattern entries use the longest matching key; a later equally long
            // key wins, as in resolve.exports.
            let mut best: Option<(usize, Option<usize>, &String, &Value)> = None;
            for (key, target) in object {
                let (captured_start, key_len) = if key.ends_with('/') && subpath.starts_with(key) {
                    (Some(key.len()), key.len())
                } else if let Some(star) = key
                    .match_indices('*')
                    .find_map(|(index, _)| (index >= 1).then_some(index))
                {
                    let prefix = &key[..star];
                    let suffix = &key[star + 1..];
                    if subpath.starts_with(prefix)
                        && subpath.ends_with(suffix)
                        && subpath.len() >= prefix.len() + suffix.len()
                    {
                        (Some(prefix.len()), key.len())
                    } else {
                        continue;
                    }
                } else {
                    continue;
                };
                if best.is_none_or(|(current, _, _, _)| key_len >= current) {
                    best = Some((key_len, captured_start, key, target));
                }
            }
            let (_, captured_start, key, target) = best?;
            let raw = resolve_target(target)?;
            let captured = captured_start.map(|start| {
                if key.ends_with('/') {
                    &subpath[start..]
                } else {
                    let star = key
                        .match_indices('*')
                        .find_map(|(index, _)| (index >= 1).then_some(index))
                        .unwrap_or(start);
                    let suffix_len = key.len() - star - 1;
                    &subpath[start..subpath.len().saturating_sub(suffix_len)]
                }
            });
            apply_pattern_capture(raw, captured)
        }
        _ => None,
    }
}

/// Resolve a package subpath through `exports` when one exists, otherwise as a
/// literal package-relative reference.
fn resource(manifest: &Manifest, subpath: &str) -> Option<String> {
    if manifest.get("exports").is_none() {
        return PackageFiles::resolve("", subpath);
    }
    let target = resolve_export_entry(manifest.get("exports")?, subpath)?;
    PackageFiles::resolve("", &target)
}

#[derive(Default)]
struct Fields {
    title: Option<String>,
    description: Option<String>,
}

fn locale_fields(bytes: &[u8]) -> std::result::Result<Fields, String> {
    let parsed: Value = match serde_json::from_slice(bytes) {
        Ok(parsed) => parsed,
        Err(error) => return Err(format!("SyntaxError: {error}")),
    };
    let Some(object) = parsed.as_object() else {
        return Err("must be a JSON object".into());
    };
    let Some(meta) = object.get("meta") else {
        return Ok(Fields::default());
    };
    let Some(meta) = meta.as_object() else {
        return Err("meta must be an object".into());
    };
    let mut fields = Fields::default();
    for key in ["title", "description"] {
        let Some(value) = meta.get(key) else { continue };
        let Some(value) = value.as_str().filter(|value| !value.trim().is_empty()) else {
            return Err(format!("meta.{key} must be a non-empty string"));
        };
        if key == "title" {
            fields.title = Some(value.to_owned());
        } else {
            fields.description = Some(value.to_owned());
        }
    }
    Ok(fields)
}

fn posix_dirname(path: &str) -> String {
    match path.rfind('/') {
        Some(0) => "/".into(),
        Some(index) => path[..index].to_owned(),
        None => ".".into(),
    }
}

fn posix_join(dir: &str, name: &str) -> String {
    if dir.is_empty() || dir == "." {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

async fn dictionaries(
    files: &PackageFiles,
    manifest: &Manifest,
    warn: &(dyn Fn(String) + Sync),
) -> Result<BTreeMap<String, Fields>> {
    let mut result = BTreeMap::<String, Fields>::new();
    let Some(english) = resource(manifest, "./locale/en.json") else {
        return Ok(result);
    };
    if files.file(&english).is_none() {
        return Ok(result);
    }
    let dir = posix_dirname(&english);
    let list_dir = if dir == "." { "" } else { dir.as_str() };
    let language_id = regex::Regex::new(r"^[A-Za-z]{2,8}(?:-[A-Za-z0-9]{1,8})*$").unwrap();
    for name in files.file_names(list_dir) {
        if !name.ends_with(".json") {
            continue;
        }
        let language = &name[..name.len() - 5];
        let path = resource(manifest, &format!("./locale/{name}"));
        let bytes = if path
            .as_deref()
            .is_some_and(|path| posix_dirname(path) == dir)
        {
            files.read(path.as_deref().unwrap_or_default()).await?
        } else {
            None
        };
        let lowercase = language.to_lowercase();
        let fields = if !language_id.is_match(language) {
            Err("its name is not a language id".to_owned())
        } else if result.contains_key(&lowercase) {
            Err(format!("duplicates locale {lowercase}"))
        } else if bytes.is_none() {
            Err(format!("./locale/{name} does not resolve into {dir}"))
        } else {
            locale_fields(&bytes.unwrap_or_default())
        };
        match fields {
            Ok(fields) => {
                result.insert(lowercase, fields);
            }
            Err(reason) => warn(format!(
                "locale file {} ignored: {reason}",
                posix_join(list_dir, &name)
            )),
        }
    }
    Ok(result)
}

fn localized(
    field: &str,
    locales: &BTreeMap<String, Fields>,
    fallback: Option<String>,
) -> Option<Value> {
    let translated = locales
        .iter()
        .filter_map(|(language, fields)| {
            let value = if field == "title" {
                fields.title.as_ref()
            } else {
                fields.description.as_ref()
            };
            value.map(|value| (language.clone(), value.clone()))
        })
        .collect::<Vec<_>>();
    if translated.is_empty() {
        return fallback.map(Value::String);
    }
    let english = locales
        .get("en")
        .and_then(|fields| {
            if field == "title" {
                fields.title.clone()
            } else {
                fields.description.clone()
            }
        })
        .or(fallback)?;
    if translated.len() == 1 && translated[0].0 == "en" {
        return Some(Value::String(english));
    }
    let mut object = Map::new();
    object.insert("en".into(), Value::String(english));
    for (language, value) in translated {
        if language != "en" {
            object.insert(language, Value::String(value));
        }
    }
    Some(Value::Object(object))
}

fn hosted_repository_url(declared: &str) -> Option<String> {
    let without_committish = declared.split('#').next().unwrap_or(declared).trim();
    let shorthand =
        regex::Regex::new(r"^(?:(github|gitlab|bitbucket):)?([A-Za-z0-9_.-]+)/([A-Za-z0-9_.~-]+)$")
            .unwrap();
    if let Some(captures) = shorthand.captures(without_committish) {
        let host = captures
            .get(1)
            .map(|host| host.as_str())
            .unwrap_or("github");
        let owner = captures.get(2)?.as_str();
        let repo = captures.get(3)?.as_str().trim_end_matches(".git");
        let host = match host {
            "github" => "github.com",
            "gitlab" => "gitlab.com",
            "bitbucket" => "bitbucket.org",
            _ => return None,
        };
        return Some(format!("https://{host}/{owner}/{repo}"));
    }
    let scp = regex::Regex::new(
        r"^(?:git@|ssh://git@)(github\.com|gitlab\.com|bitbucket\.org)[:/](.+?)(?:\.git)?$",
    )
    .unwrap();
    if let Some(captures) = scp.captures(without_committish) {
        return Some(format!(
            "https://{}/{}",
            captures.get(1)?.as_str(),
            captures.get(2)?.as_str()
        ));
    }
    let plain = without_committish
        .strip_prefix("git+")
        .unwrap_or(without_committish);
    let url = Url::parse(plain).ok()?;
    if matches!(
        url.host_str(),
        Some("github.com" | "gitlab.com" | "bitbucket.org")
    ) || matches!(url.scheme(), "http" | "https")
    {
        if matches!(url.scheme(), "http" | "https" | "ssh" | "git+ssh") {
            let mut clean = Url::parse(&format!(
                "https://{}{}",
                url.host_str()?,
                url.path().trim_end_matches(".git")
            ))
            .ok()?;
            if matches!(plain.split("://").next(), Some("http" | "https")) {
                clean = Url::parse(plain).ok()?;
                clean.set_username("").ok()?;
                clean.set_password(None).ok()?;
                clean.set_query(None);
                clean.set_fragment(None);
                let path = clean.path().trim_end_matches(".git").to_owned();
                clean.set_path(&path);
            }
            return Some(clean.to_string().trim_end_matches('/').to_string());
        }
    }
    None
}

fn repository_url(declared: &str) -> Option<String> {
    if let Some(hosted) = hosted_repository_url(declared) {
        if hosted.starts_with("http://") || hosted.starts_with("https://") {
            return Some(hosted);
        }
    }
    let plain = declared
        .trim()
        .strip_prefix("git+")
        .unwrap_or(declared.trim());
    let mut url = Url::parse(plain).ok()?;
    if !matches!(url.scheme(), "https" | "http") {
        return None;
    }
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    url.set_query(None);
    url.set_fragment(None);
    let path = url.path().trim_end_matches(".git").to_owned();
    url.set_path(&path);
    Some(url.to_string())
}

fn json_string(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

fn path_segment_valid(segment: &str) -> bool {
    regex::Regex::new(r"^[A-Za-z0-9._@+-]+$")
        .unwrap()
        .is_match(segment)
}

fn read_repository(
    value: Option<&Value>,
    warn: &(dyn Fn(String) + Sync),
) -> Option<Map<String, Value>> {
    let value = value?;
    let object = value.as_object();
    let declared = if let Some(object) = object {
        text(object.get("url"))
    } else {
        text(Some(value))
    };
    let declared = declared.map(|declared| declared.trim().to_owned());
    let url = declared.as_deref().and_then(repository_url);
    let Some(url) = url else {
        warn(format!(
            "package.json repository {} names no http(s) repository page; it is omitted",
            json_string(value)
        ));
        return None;
    };
    let directory_value = object.and_then(|object| object.get("directory"));
    let directory = text(directory_value).map(|directory| {
        let directory = directory.strip_prefix("./").unwrap_or(&directory);
        directory.strip_suffix('/').unwrap_or(directory).to_owned()
    });
    let valid = directory.as_ref().is_some_and(|directory| {
        directory
            .split('/')
            .all(|segment| segment != "." && segment != ".." && path_segment_valid(segment))
    });
    if directory_value.is_some() && !valid {
        warn(format!(
            "package.json repository.directory {} is not a relative directory; it is omitted",
            json_string(directory_value.unwrap_or(&Value::Null))
        ));
    }
    let mut result = Map::new();
    result.insert("url".into(), Value::String(url));
    if valid {
        result.insert(
            "directory".into(),
            Value::String(directory.unwrap_or_default()),
        );
    }
    Some(result)
}

fn extension(path: &str) -> String {
    path.rsplit('/')
        .next()
        .and_then(|name| {
            name.rsplit_once('.')
                .map(|(_, extension)| format!(".{extension}"))
        })
        .unwrap_or_default()
        .to_lowercase()
}

async fn read_icon(
    files: &PackageFiles,
    manifest: &Manifest,
) -> Result<std::result::Result<Option<(String, String, Vec<u8>)>, String>> {
    let path = if manifest.get("icon").is_none() {
        let Some(path) = resource(manifest, "./icon") else {
            return Ok(Ok(None));
        };
        if files.file(&path).is_none() {
            return Ok(Ok(None));
        }
        path
    } else {
        let Some(declared) = text(manifest.get("icon")) else {
            return Ok(Err("icon must be a relative file path".into()));
        };
        if regex::Regex::new(r"^[A-Za-z][A-Za-z\d+.-]*:")
            .unwrap()
            .is_match(&declared)
        {
            return Ok(Err("icon must be a relative file path".into()));
        }
        match PackageFiles::resolve("", &declared) {
            Some(path) => path,
            None => return Ok(Err(format!("icon {declared} is outside the package"))),
        }
    };
    let mime = match extension(&path).as_str() {
        ".svg" => "image/svg+xml",
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".webp" => "image/webp",
        _ => return Ok(Err(format!("icon {path} must be SVG, PNG, JPEG, or WebP"))),
    };
    let Some(file) = files.file(&path) else {
        return Ok(Err(format!("icon {path} is not a file in the package")));
    };
    if file.size > MAX_ICON_BYTES {
        return Ok(Err(format!("icon {path} exceeds 256 KiB")));
    }
    Ok(Ok(Some((mime.to_owned(), path, file.read().await?))))
}

/// Read display metadata, author, homepage, repository, keywords, locale
/// translations, and icon without executing package code.
pub async fn read_display_metadata(
    files: &PackageFiles,
    manifest: &Manifest,
    inline_bytes: usize,
    warn: impl Fn(String) + Sync,
) -> Result<DisplayMetadata> {
    let warn_ref = &warn;
    let locales = dictionaries(files, manifest, warn_ref).await?;
    let title = localized("title", &locales, text(manifest.get("name")));
    let description = localized("description", &locales, text(manifest.get("description")));
    let person = manifest.get("author").and_then(|author| {
        if author.is_object() {
            author.get("name")
        } else {
            Some(author)
        }
    });
    let author = person
        .and_then(Value::as_str)
        .map(|person| {
            regex::Regex::new(r"<[^>]*>|\([^)]*\)")
                .unwrap()
                .replace_all(person, "")
                .trim()
                .to_owned()
        })
        .filter(|person| !person.is_empty());
    let homepage = text(manifest.get("homepage"));
    let linkable = homepage.as_ref().is_some_and(|homepage| {
        Url::parse(homepage).is_ok_and(|url| matches!(url.scheme(), "https" | "http"))
    });
    if homepage.is_some() && !linkable {
        warn(format!(
            "package.json homepage {} is not an http(s) URL; it is omitted",
            json_string(&Value::String(homepage.clone().unwrap_or_default()))
        ));
    }
    let repository = read_repository(manifest.get("repository"), warn_ref);
    let keywords = manifest.get("keywords").and_then(|keywords| {
        keywords
            .as_array()
            .filter(|items| items.iter().all(Value::is_string))
            .cloned()
    });
    if manifest.get("keywords").is_some() && keywords.is_none() {
        warn("package.json keywords must be an array of strings; it is omitted".into());
    }

    let mut display = Map::new();
    if let Some(title) = title {
        display.insert("title".into(), title);
    }
    if let Some(description) = description {
        display.insert("description".into(), description);
    }
    if let Some(author) = author {
        display.insert("author".into(), Value::String(author));
    }
    if linkable {
        display.insert(
            "homepage".into(),
            Value::String(homepage.unwrap_or_default()),
        );
    }
    if let Some(repository) = repository {
        display.insert("repository".into(), Value::Object(repository));
    }
    if let Some(keywords) = keywords {
        let mut metadata = Map::new();
        metadata.insert("keywords".into(), Value::Array(keywords));
        display.insert("metadata".into(), Value::Object(metadata));
    }

    let icon = read_icon(files, manifest).await?;
    let icon_file = match icon {
        Err(message) => {
            warn(format!("{message}; the icon is omitted"));
            None
        }
        Ok(None) => None,
        Ok(Some((mime, path, bytes))) => {
            if bytes.len() <= inline_bytes {
                display.insert(
                    "icon".into(),
                    Value::String(format!(
                        "data:{mime};base64,{}",
                        base64::engine::general_purpose::STANDARD.encode(&bytes)
                    )),
                );
                None
            } else {
                let digest = Sha256::digest(&bytes);
                let file = format!("icons/{}{}", hex::encode(&digest[..8]), extension(&path));
                display.insert("icon".into(), Value::String(file.clone()));
                Some(IconFile { path: file, bytes })
            }
        }
    };
    Ok(DisplayMetadata { display, icon_file })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u019b::files::{FileEntry, PackageFiles};

    fn tree(entries: &[(&str, &str)]) -> PackageFiles {
        PackageFiles::new(
            entries
                .iter()
                .map(|(path, text)| ((*path).to_owned(), FileEntry::bytes(text.as_bytes())))
                .collect(),
        )
    }

    #[test]
    fn display_reads_locales_and_icon() {
        let files = tree(&[
            ("locale/en.json", r#"{"meta":{"title":"Alpha"}}"#),
            (
                "locale/zh.json",
                r#"{"meta":{"title":"甲","description":"做甲"}}"#,
            ),
            ("icon.svg", "<svg/>"),
        ]);
        let result = dsh_prelude::futures::executor::block_on(read_display_metadata(
            &files,
            &serde_json::json!({"name":"dsh-a","description":"Does A","icon":"./icon.svg"}),
            100,
            |_| {},
        ))
        .unwrap();
        assert_eq!(
            result.display.get("title"),
            Some(&serde_json::json!({"en":"Alpha","zh":"甲"}))
        );
        assert_eq!(
            result.display.get("icon"),
            Some(&Value::String("data:image/svg+xml;base64,PHN2Zy8+".into()))
        );
    }

    #[test]
    fn resolves_exports_patterns() {
        let manifest = serde_json::json!({"exports":{"./locale/*":"./dist/locale/*","./icon":{"types":"./icon.d.ts","default":"./art/icon.svg"}}});
        assert_eq!(
            resource(&manifest, "./locale/en.json").as_deref(),
            Some("dist/locale/en.json")
        );
        assert_eq!(
            resource(&manifest, "./icon").as_deref(),
            Some("art/icon.svg")
        );
    }

    #[test]
    fn repository_oracle_cases() {
        for (declared, expected) in [
            ("github:jane/dsh-a", "https://github.com/jane/dsh-a"),
            ("jane/dsh-a", "https://github.com/jane/dsh-a"),
            ("  github:jane/dsh-a  ", "https://github.com/jane/dsh-a"),
            (
                "github:jane/dsh-a#semver:^1",
                "https://github.com/jane/dsh-a",
            ),
        ] {
            assert_eq!(
                repository_url(declared).as_deref(),
                Some(expected),
                "{declared}"
            );
        }
        assert_eq!(
            repository_url("git+https://u:p@git.example/g/sub/r.git?x=1#main").as_deref(),
            Some("https://git.example/g/sub/r")
        );
        assert_eq!(
            repository_url("git+ssh://git@github.com/jane/plugins.git").as_deref(),
            Some("https://github.com/jane/plugins")
        );
    }
}
