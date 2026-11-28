//! File-address, suffix-matching, and renderer-registry behavior ported from
//! `client/document/*` and `client/definition.ts`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use dsh_prelude::serde::{Deserialize, Serialize};

pub const TEXTPREVIEW_KIND: &str = "text";
pub const TEXTPREVIEW_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview";
pub const FILE_ADDRESS_PREFIX: &str = "dsh-resource://file/";

/// Normalize one declared suffix for comparison.
pub fn normalize_suffix(extension: &str) -> String {
    let lower = extension.to_lowercase();
    lower.strip_prefix('.').unwrap_or(&lower).to_owned()
}

/// The lowercased final path segment suffix matching uses.
pub fn document_file_name(path: &str) -> String {
    let normalized = path.replace('\\', "/").to_lowercase();
    normalized
        .rsplit('/')
        .next()
        .unwrap_or(normalized.as_str())
        .to_owned()
}

/// The longest declared suffix ending the filename, or zero.
pub fn matched_suffix_length(name: &str, extensions: &[String]) -> usize {
    extensions
        .iter()
        .map(|extension| normalize_suffix(extension))
        .filter(|extension| name.ends_with(&format!(".{extension}")))
        .map(|extension| extension.len())
        .max()
        .unwrap_or(0)
}

const UNVIEWABLE_BINARY_EXTENSIONS: &[&str] = &[
    // video
    "mp4", "mov", "avi", "mkv", "webm", "flv", "wmv", "m4v", // audio
    "mp3", "wav", "flac", "ogg", "m4a", "aac", "wma", "opus", // archives
    "zip", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "tar", "jar",
    // office documents (`key` intentionally remains viewable as text)
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "pages", "numbers",
    // executables and compiled objects
    "exe", "dll", "so", "dylib", "bin", "o", "class", "pyc", "wasm", // fonts
    "ttf", "otf", "woff", "woff2", "eot", // disk images and databases
    "dmg", "iso", "img", "sqlite", "db",
    // design documents and image formats without a renderer
    "psd", "ai", "sketch", "tiff", "tif", "heic", "heif", "avif",
];

/// Whether a filename's suffix is a known binary container no renderer claims.
pub fn unviewable_binary_path(path: &str) -> bool {
    let name = document_file_name(path);
    UNVIEWABLE_BINARY_EXTENSIONS
        .iter()
        .any(|extension| name.ends_with(&format!(".{extension}")))
}

/// Component-decode exactly one URI component. Malformed percent escapes and
/// escaped bytes that are not valid UTF-8 are rejected, matching
/// `decodeURIComponent`.
pub fn decode_uri_component(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            output.push(bytes[index]);
            index += 1;
            continue;
        }
        if index + 2 >= bytes.len() {
            return None;
        }
        let hex = &input[index + 1..index + 3];
        let value = u8::from_str_radix(hex, 16).ok()?;
        output.push(value);
        index += 3;
    }
    String::from_utf8(output).ok()
}

fn encode_uri_component(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::new();
    for &byte in input.as_bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            );
        if keep {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 15) as usize] as char);
        }
    }
    out
}

fn encode_segment(segment: &str) -> String {
    encode_uri_component(segment).replace("%3A", ":")
}

fn encode_path(path: &str) -> String {
    path.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// Build the address of a file read through one Session.
pub fn session_file_address(session_id: &str, path: &str) -> String {
    let mut normalized = path.replace('\\', "/");
    while let Some(rest) = normalized.strip_prefix("./") {
        normalized = rest.to_owned();
    }
    format!(
        "{FILE_ADDRESS_PREFIX}session/{}/{}",
        encode_segment(session_id),
        encode_path(&normalized)
    )
}

/// Build the address of a file by its absolute path.
pub fn absolute_file_address(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let unc = normalized.starts_with("//");
    let absolute = normalized.trim_start_matches('/');
    format!(
        "{FILE_ADDRESS_PREFIX}absolute/{}{}",
        if unc { "/" } else { "" },
        encode_path(absolute)
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileAddress {
    Session { session_id: String, path: String },
    Absolute { path: String },
}

fn is_drive_segment(segment: &str) -> bool {
    segment.len() == 2
        && segment.as_bytes()[0].is_ascii_alphabetic()
        && segment.as_bytes()[1] == b':'
}

/// Read a file address without resolving `.` or `..`; query and fragment are ignored.
pub fn parse_file_address(address: &str) -> Option<FileAddress> {
    let rest = address.strip_prefix(FILE_ADDRESS_PREFIX)?;
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let parts: Vec<&str> = rest[..end].split('/').collect();
    match parts.first().copied() {
        Some("session") => {
            if parts.len() < 3 || parts[1].is_empty() {
                return None;
            }
            let session_id = decode_uri_component(parts[1])?;
            let mut segments = Vec::new();
            for segment in &parts[2..] {
                segments.push(decode_uri_component(segment)?);
            }
            Some(FileAddress::Session {
                session_id,
                path: segments.join("/"),
            })
        }
        Some("absolute") => {
            let rest = &parts[1..];
            let unc = rest.first() == Some(&"") && rest.len() > 1;
            let raw = if unc { &rest[1..] } else { rest };
            if raw.is_empty() || raw[0].is_empty() {
                return None;
            }
            let mut segments = Vec::new();
            for segment in raw {
                segments.push(decode_uri_component(segment)?);
            }
            let joined = segments.join("/");
            let path = if unc {
                format!("//{joined}")
            } else if is_drive_segment(&segments[0]) {
                joined
            } else {
                format!("/{joined}")
            };
            Some(FileAddress::Absolute { path })
        }
        _ => None,
    }
}

/// The session and workspace path one Session-scoped file address names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionFile {
    pub session_id: String,
    pub path: String,
}

/// Translate a tab resource address into Host read authority.
pub fn host_file_of(address: &str) -> Result<SessionFile, String> {
    match parse_file_address(address) {
        Some(FileAddress::Session { session_id, path }) => Ok(SessionFile { session_id, path }),
        _ => Err(format!(
            "ui-sidebar-documentpreview: not a session file address \"{address}\""
        )),
    }
}

/// Decode the basename shown on a text-preview tab.
pub fn basename_of(address: &str) -> String {
    let name = &address[address.rfind('/').map_or(0, |index| index + 1)..];
    if name.is_empty() {
        return address.to_owned();
    }
    decode_uri_component(name).unwrap_or_else(|| name.to_owned())
}

/// Whether a path is absolute in either spelling the Host accepts.
pub fn is_absolute_workspace_path(path: &str) -> bool {
    path.starts_with('/')
        || (path.len() >= 3
            && path.as_bytes()[0].is_ascii_alphabetic()
            && path.as_bytes()[1] == b':'
            && matches!(path.as_bytes()[2], b'/' | b'\\'))
        || path.starts_with("\\\\")
}

/// Split a workspace path into its directory prefix and final segment.
pub fn path_parts_of(path: &str) -> (String, String) {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return (String::new(), path.to_owned());
    }
    let cut = trimmed.rfind(['/', '\\']).map_or(0, |index| index + 1);
    (trimmed[..cut].to_owned(), trimmed[cut..].to_owned())
}

/// Shared text or byte reads, or content loading owned by the renderer.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub enum DocumentLoadMode {
    #[serde(rename = "text-pages")]
    TextPages,
    #[serde(rename = "bytes-complete")]
    BytesComplete,
    #[serde(rename = "renderer")]
    Renderer,
}

impl Default for DocumentLoadMode {
    fn default() -> Self {
        Self::TextPages
    }
}

/// One renderer implementation, independent of component registration.
#[derive(Clone, Debug)]
pub struct DocumentPreviewDefinition {
    pub id: String,
    pub extensions: Vec<String>,
    pub binary_extensions: Option<Vec<String>>,
    /// `true` represents the later/default `extension` band; `false` is `builtin`.
    pub builtin: bool,
    pub title: String,
    pub loading: DocumentLoadMode,
    pub wrap: Option<bool>,
    pub source_lines: Option<bool>,
}

impl DocumentPreviewDefinition {
    pub fn new(
        id: impl Into<String>,
        extensions: impl IntoIterator<Item = impl Into<String>>,
        title: impl Into<String>,
        loading: DocumentLoadMode,
    ) -> Self {
        Self {
            id: id.into(),
            extensions: extensions.into_iter().map(Into::into).collect(),
            binary_extensions: None,
            builtin: false,
            title: title.into(),
            loading,
            wrap: None,
            source_lines: None,
        }
    }
}

fn rank_candidates(
    definitions: &[DocumentPreviewDefinition],
    path: &str,
) -> Vec<(usize, usize, usize)> {
    let name = document_file_name(path);
    definitions
        .iter()
        .enumerate()
        .map(|(order, definition)| {
            (
                order,
                usize::from(!definition.builtin),
                matched_suffix_length(&name, &definition.extensions),
            )
        })
        .collect()
}

/// Rank matching implementations without consulting mutable service state.
pub fn matching_document_previews(
    definitions: &[DocumentPreviewDefinition],
    path: &str,
) -> Vec<DocumentPreviewDefinition> {
    let mut candidates = rank_candidates(definitions, path);
    candidates.sort_by(
        |(left_order, left_rank, left_length), (right_order, right_rank, right_length)| {
            right_rank
                .cmp(left_rank)
                .then(right_length.cmp(left_length))
                .then(left_order.cmp(right_order))
        },
    );
    candidates
        .into_iter()
        .filter(|(_, _, length)| *length > 0)
        .map(|(order, _, _)| definitions[order].clone())
        .collect()
}

/// Whether any implementation declares the filename's suffix binary.
pub fn binary_document_path(definitions: &[DocumentPreviewDefinition], path: &str) -> bool {
    let name = document_file_name(path);
    definitions.iter().any(|definition| {
        definition
            .binary_extensions
            .as_ref()
            .is_some_and(|extensions| matched_suffix_length(&name, extensions) > 0)
    })
}

struct RegistryInner {
    registered: Vec<(String, DocumentPreviewDefinition)>,
    listeners: BTreeMap<u64, Box<dyn Fn()>>,
    next_listener: u64,
}

/// Observable registry of all live implementations.
///
/// The registry is reference-counted so the disposer returned by [`register`]
/// has the same idempotent lifetime semantics as the TypeScript closure.
#[derive(Clone)]
pub struct DocumentPreviewRegistry {
    inner: Rc<RefCell<RegistryInner>>,
    snapshot: Rc<RefCell<Vec<DocumentPreviewDefinition>>>,
}

impl Default for DocumentPreviewRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl DocumentPreviewRegistry {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(RegistryInner {
                registered: Vec::new(),
                listeners: BTreeMap::new(),
                next_listener: 0,
            })),
            snapshot: Rc::new(RefCell::new(Vec::new())),
        }
    }

    pub fn snapshot(&self) -> Vec<DocumentPreviewDefinition> {
        self.snapshot.borrow().clone()
    }

    /// Observe registration changes. The returned closure is an idempotent disposer.
    pub fn subscribe(&self, listener: Box<dyn Fn()>) -> impl FnMut() + 'static {
        let id = {
            let mut inner = self.inner.borrow_mut();
            inner.next_listener += 1;
            let id = inner.next_listener;
            inner.listeners.insert(id, listener);
            id
        };
        let inner = Rc::clone(&self.inner);
        let active = Cell::new(true);
        move || {
            if active.replace(false) {
                inner.borrow_mut().listeners.remove(&id);
            }
        }
    }

    /// Register metadata, returning an idempotent disposer.
    pub fn register(
        &self,
        definition: DocumentPreviewDefinition,
    ) -> Result<impl FnMut() + 'static, String> {
        {
            let inner = self.inner.borrow();
            if inner.registered.iter().any(|(id, _)| id == &definition.id) {
                return Err(format!(
                    "documentPreviews: duplicate implementation \"{}\"",
                    definition.id
                ));
            }
        }
        let declared: Vec<String> = definition
            .extensions
            .iter()
            .map(|s| normalize_suffix(s))
            .collect();
        for extension in definition.binary_extensions.as_deref().unwrap_or(&[]) {
            if !declared.contains(&normalize_suffix(extension)) {
                return Err(format!(
                    "documentPreviews: \"{}\" declares binary suffix \"{extension}\" outside its extensions",
                    definition.id
                ));
            }
        }
        let id = definition.id.clone();
        self.inner
            .borrow_mut()
            .registered
            .push((id.clone(), definition));
        self.publish();
        let registry = self.clone();
        let active = Cell::new(true);
        Ok(move || {
            if active.replace(false) {
                registry
                    .inner
                    .borrow_mut()
                    .registered
                    .retain(|(registered, _)| registered != &id);
                registry.publish();
            }
        })
    }

    /// List every matching implementation in automatic-selection order.
    pub fn candidates(&self, path: &str) -> Vec<DocumentPreviewDefinition> {
        matching_document_previews(&self.snapshot.borrow(), path)
    }

    fn publish(&self) {
        let definitions = self
            .inner
            .borrow()
            .registered
            .iter()
            .map(|(_, definition)| definition.clone())
            .collect::<Vec<_>>();
        *self.snapshot.borrow_mut() = definitions;
        for listener in self.inner.borrow().listeners.values() {
            listener();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition(id: &str, extensions: &[&str]) -> DocumentPreviewDefinition {
        DocumentPreviewDefinition::new(
            id,
            extensions.iter().copied(),
            id,
            DocumentLoadMode::TextPages,
        )
    }

    #[test]
    fn suffixes_are_normalized_and_longest_match_wins() {
        assert_eq!(normalize_suffix(".TGZ"), "tgz");
        assert_eq!(document_file_name("C:\\Work\\README.MD"), "readme.md");
        assert_eq!(
            matched_suffix_length("archive.tar.gz", &["gz".into(), "tar.gz".into()]),
            6
        );
        assert_eq!(matched_suffix_length("xgz", &["gz".into()]), 0);
    }

    #[test]
    fn matching_uses_extension_band_then_suffix_then_registration_order() {
        let mut builtin = definition("builtin", &["md"]);
        builtin.builtin = true;
        let long = definition("long", &["tar.gz"]);
        let short = definition("short", &["gz"]);
        let ordered =
            matching_document_previews(&[short.clone(), long.clone(), builtin.clone()], "x.tar.gz");
        assert_eq!(
            ordered.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
            ["long", "short"]
        );
        let ordered = matching_document_previews(&[definition("a", &["md"]), builtin], "x.md");
        assert_eq!(ordered[0].id, "a");
    }

    #[test]
    fn registry_rejects_duplicates_and_stray_binary_suffixes() {
        let registry = DocumentPreviewRegistry::new();
        let first = definition("one", &["md"]);
        let dispose = registry.register(first.clone()).unwrap();
        assert!(registry.register(first).is_err());
        let mut stray = definition("two", &["txt"]);
        stray.binary_extensions = Some(vec!["md".into()]);
        assert!(registry.register(stray).is_err());
        drop(dispose);
    }

    #[test]
    fn registration_disposal_is_idempotent_and_publishes_snapshots() {
        let registry = DocumentPreviewRegistry::new();
        let notifications = Rc::new(Cell::new(0));
        let count = Rc::clone(&notifications);
        let unsubscribe = registry.subscribe(Box::new(move || {
            count.set(count.get() + 1);
        }));
        let mut dispose = registry.register(definition("one", &["md"])).unwrap();
        assert_eq!(registry.snapshot().len(), 1);
        dispose();
        dispose();
        assert!(registry.snapshot().is_empty());
        assert_eq!(notifications.get(), 2);
        drop(unsubscribe);
    }

    #[test]
    fn parses_session_and_absolute_file_addresses_without_resolving_dot_segments() {
        assert_eq!(
            parse_file_address("dsh-resource://file/session/s%2F1/work/a%20b%23c.md"),
            Some(FileAddress::Session {
                session_id: "s/1".into(),
                path: "work/a b#c.md".into(),
            })
        );
        assert_eq!(
            parse_file_address("dsh-resource://file/absolute/C:/w/a.md"),
            Some(FileAddress::Absolute {
                path: "C:/w/a.md".into(),
            })
        );
        assert_eq!(
            parse_file_address("dsh-resource://file/absolute//server/share/a.md"),
            Some(FileAddress::Absolute {
                path: "//server/share/a.md".into(),
            })
        );
        assert!(parse_file_address("dsh-resource://file/session/s-1/%ZZ.md").is_none());
    }

    #[test]
    fn basename_and_host_file_match_the_address_contract() {
        assert_eq!(
            basename_of("dsh-resource://file/session/s-1/work/a%20b%23c.md"),
            "a b#c.md"
        );
        assert_eq!(
            basename_of("dsh-resource://file/session/s-1/work/%E0%A4%A"),
            "%E0%A4%A"
        );
        assert_eq!(
            host_file_of("dsh-resource://file/session/s%2F1/work/a%20b.md").unwrap(),
            SessionFile {
                session_id: "s/1".into(),
                path: "work/a b.md".into(),
            }
        );
        assert!(host_file_of("dsh-resource://file/absolute/etc/hosts").is_err());
    }

    #[test]
    fn known_binary_suffixes_are_unviewable() {
        assert!(unviewable_binary_path("movie.MP4"));
        assert!(unviewable_binary_path("archive.tar.gz"));
        assert!(!unviewable_binary_path("auth.key"));
        assert!(!unviewable_binary_path("notes.md"));
    }
}
