//! Plugin detail document selection and read-only file-source vocabulary.

use std::io;
use std::path::Path;

use dsh_prelude::serde_json::Value as JsonValue;

/// Why a detail document or image cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailFailureReason {
    TooLarge,
    Network,
    Denied,
    GitUnavailable,
    Invalid,
}

impl DetailFailureReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TooLarge => "too-large",
            Self::Network => "network",
            Self::Denied => "denied",
            Self::GitUnavailable => "git-unavailable",
            Self::Invalid => "invalid",
        }
    }
}

/// A public CDN that serves single files of published npm package versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NpmFileSource {
    Jsdelivr,
    Unpkg,
    Npmmirror,
}

pub const NPM_FILE_SOURCES: &[NpmFileSource] = &[
    NpmFileSource::Jsdelivr,
    NpmFileSource::Unpkg,
    NpmFileSource::Npmmirror,
];

/// Detail failure carrying the stable machine-routable reason.
#[derive(Debug)]
pub struct DetailFailure {
    pub reason: DetailFailureReason,
    pub message: String,
}

impl DetailFailure {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            reason: DetailFailureReason::Invalid,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for DetailFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for DetailFailure {}

/// The languages a document is chosen in: language, each shorter prefix, then English.
pub fn language_chain(language: &str) -> Result<Vec<String>, DetailFailure> {
    let id = language.to_ascii_lowercase();
    let valid = !id.is_empty()
        && id.split('-').enumerate().all(|(index, part)| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && if index == 0 {
                    (2..=8).contains(&part.len()) && part.chars().all(|c| c.is_ascii_lowercase())
                } else {
                    part.len() <= 8
                }
        });
    if !valid {
        return Err(DetailFailure::invalid(format!(
            "Not a language id: {language}"
        )));
    }
    let parts: Vec<_> = id.split('-').collect();
    let mut chain = Vec::new();
    for end in (1..=parts.len()).rev() {
        chain.push(parts[..end].join("-"));
    }
    if !chain.iter().any(|item| item == "en") {
        chain.push("en".to_string());
    }
    chain.dedup();
    Ok(chain)
}

/// Validate a locale `meta.detail` value as a `/`-separated Markdown path inside the package.
pub fn detail_path(value: Option<&str>, label: &str) -> Result<Option<String>, DetailFailure> {
    let Some(value) = value else { return Ok(None) };
    let invalid = |rule: &str| DetailFailure::invalid(format!("{label} {rule}"));
    if value.trim().is_empty() {
        return Err(invalid("must be a non-empty string"));
    }
    if value.contains('\\')
        || value
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..")
        || value.split_once(':').is_some_and(|(scheme, _)| {
            scheme
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
        })
    {
        return Err(invalid("must be a relative path inside the package"));
    }
    if !(value.to_ascii_lowercase().ends_with(".md")
        || value.to_ascii_lowercase().ends_with(".markdown"))
    {
        return Err(invalid("must name a Markdown file"));
    }
    Ok(Some(value.to_string()))
}

/// Decode Markdown as UTF-8 without BOM or leading YAML front matter.
pub fn markdown_of(bytes: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(bytes).into_owned();
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    if let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    {
        for ending in ["\n---", "\r\n---"] {
            if let Some(index) = rest.find(ending) {
                let after = &rest[index + ending.len()..];
                let after = after.trim_start_matches([' ', '\t']);
                if after.starts_with("\r\n") {
                    return after[2..].to_string();
                }
                if after.starts_with('\n') {
                    return after[1..].to_string();
                }
                if after.is_empty() {
                    return String::new();
                }
            }
        }
    }
    text
}

/// A package's detail document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageDocument {
    pub origin: DocumentOrigin,
    pub path: String,
    pub markdown: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentOrigin {
    Locale,
    Readme,
}

pub const README_NAMES: &[&str] = &[
    "README.md",
    "readme.md",
    "README.markdown",
    "readme.markdown",
    "README",
    "readme",
];

/// Join POSIX-style package paths.
pub fn join_path(dir: &str, child: &str) -> String {
    if dir.is_empty() {
        child.to_string()
    } else {
        format!("{dir}/{child}")
    }
}

fn read_limited(path: &Path, max_bytes: u64) -> Result<Option<Vec<u8>>, DetailFailure> {
    let Ok(metadata) = std::fs::metadata(path) else {
        return Ok(None);
    };
    if !metadata.is_file() {
        return Ok(None);
    }
    if metadata.len() > max_bytes {
        return Err(DetailFailure {
            reason: DetailFailureReason::TooLarge,
            message: format!("{} exceeds {max_bytes} bytes", path.display()),
        });
    }
    std::fs::read(path)
        .map(Some)
        .map_err(|error| DetailFailure {
            reason: if error.kind() == io::ErrorKind::PermissionDenied {
                DetailFailureReason::Denied
            } else {
                DetailFailureReason::Network
            },
            message: format!("{}: {error}", path.display()),
        })
}

/// Read a local package's detail document: first `meta.detail` along the language chain,
/// otherwise its README.
pub fn read_package_document_local(
    package_root: impl AsRef<Path>,
    dir: &str,
    languages: &[String],
    max_bytes: u64,
) -> Result<Option<PackageDocument>, DetailFailure> {
    let root = package_root.as_ref().join(dir);
    for language in languages {
        let mut names = vec![language.clone()];
        let parts: Vec<_> = language.split('-').collect();
        if parts.len() == 2 && parts[1].len() == 2 {
            names.push(format!("{}-{}", parts[0], parts[1].to_uppercase()));
        }
        for name in names {
            let relative = join_path(dir, &format!("locale/{name}.json"));
            let path = package_root.as_ref().join(&relative);
            let Some(bytes) = read_limited(&path, max_bytes)? else {
                continue;
            };
            let value: JsonValue = dsh_prelude::serde_json::from_slice(&bytes)
                .map_err(|error| DetailFailure::invalid(format!("{relative}: {error}")))?;
            let detail = value
                .get("meta")
                .and_then(|meta| meta.get("detail"))
                .and_then(JsonValue::as_str);
            let validated = detail_path(detail, &format!("{relative}: meta.detail"))?;
            if let Some(detail) = validated {
                let doc_rel = join_path(dir, &detail);
                let Some(bytes) = read_limited(&package_root.as_ref().join(&doc_rel), max_bytes)?
                else {
                    return Err(DetailFailure::invalid(format!(
                        "{doc_rel}, named by meta.detail, does not exist"
                    )));
                };
                return Ok(Some(PackageDocument {
                    origin: DocumentOrigin::Locale,
                    path: doc_rel,
                    markdown: markdown_of(&bytes),
                }));
            }
            break;
        }
    }
    for name in README_NAMES {
        let relative = join_path(dir, name);
        if let Some(bytes) = read_limited(&root.join(name), max_bytes)? {
            return Ok(Some(PackageDocument {
                origin: DocumentOrigin::Readme,
                path: relative,
                markdown: markdown_of(&bytes),
            }));
        }
    }
    Ok(None)
}

fn media_type_for_extension(extension: &str) -> Option<&'static str> {
    Some(match extension {
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".avif" => "image/avif",
        ".svg" => "image/svg+xml",
        _ => return None,
    })
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn normalize_detail_path(input: &str) -> Option<String> {
    let mut parts = Vec::new();
    for segment in input.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return None;
                }
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Resolve an image destination a document writes.
pub fn detail_image(document: &str, authored: &str) -> Option<DetailImage> {
    let without_suffix = authored.split(['?', '#']).next().unwrap_or("");
    let decoded = percent_decode(without_suffix)?;
    if decoded.contains('\\') || decoded.contains('\0') {
        return None;
    }
    let joined = if decoded.starts_with('/') {
        decoded.trim_start_matches('/').to_string()
    } else {
        let base = document.rsplit_once('/').map_or("", |(dir, _)| dir);
        if base.is_empty() {
            decoded
        } else {
            format!("{base}/{decoded}")
        }
    };
    let path = normalize_detail_path(&joined)?;
    let dot = path.rfind('.')?;
    let extension = path[dot..].to_ascii_lowercase();
    let media_type = media_type_for_extension(&extension)?;
    Some(DetailImage {
        path,
        media_type: media_type.to_string(),
    })
}

/// One image served beside a detail document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailImage {
    pub path: String,
    pub media_type: String,
}

/// Response metadata for an image read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailImageResponse {
    pub body: Vec<u8>,
    pub media_type: String,
}

pub fn detail_image_response(image: DetailImage, body: Vec<u8>) -> DetailImageResponse {
    DetailImageResponse {
        body,
        media_type: image.media_type,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_chain_uses_prefixes_then_english() {
        assert_eq!(language_chain("zh-CN").unwrap(), vec!["zh-cn", "zh", "en"]);
        assert_eq!(language_chain("en").unwrap(), vec!["en"]);
        assert!(language_chain("not a language").is_err());
    }

    #[test]
    fn markdown_removes_bom_and_front_matter() {
        assert_eq!(markdown_of(b"\xef\xbb\xbf---\ntitle: x\n---\n# Hi"), "# Hi");
    }

    #[test]
    fn detail_paths_and_images_stay_inside_package() {
        assert_eq!(
            detail_path(Some("docs/detail.md"), "x").unwrap().as_deref(),
            Some("docs/detail.md")
        );
        assert!(detail_path(Some("../x.md"), "x").is_err());
        assert_eq!(
            detail_image("docs/detail.md", "../img/a.png").unwrap().path,
            "img/a.png"
        );
        assert_eq!(
            detail_image("docs/detail.md", "/img/a.svg")
                .unwrap()
                .media_type,
            "image/svg+xml"
        );
        assert!(detail_image("docs/detail.md", "../../outside.png").is_none());
    }
}
