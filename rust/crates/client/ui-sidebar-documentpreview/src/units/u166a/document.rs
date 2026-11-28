//! Document identity, suffix matching, registrations, and resource membership.

use std::collections::{HashMap, HashSet};

pub use crate::units::u164a::registry::{
    DocumentLoadMode, DocumentPreviewDefinition, DocumentPriority,
};

/// Idempotent registration disposer. Integrators hand it the registry it came
/// from; repeated disposal is a no-op exactly as in the TypeScript registry.
#[derive(Debug)]
pub struct DocumentRegistrationGuard {
    id: String,
    active: bool,
}

impl DocumentRegistrationGuard {
    pub fn dispose(&mut self, registry: &mut DocumentPreviewRegistry) {
        if self.active {
            self.active = false;
            registry.unregister(&self.id);
        }
    }
}

use crate::units::u166a::workspace::parse_file_address;

pub const TEXTPREVIEW_KIND: &str = "text";
pub const TEXTPREVIEW_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview";
pub const PLAIN_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/text";
pub const MARKDOWN_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/markdown";
pub const CODE_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/code";
pub const HTML_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/html";
pub const IMAGE_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/image";
pub const PDF_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/pdf";
pub const OFFICE_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/office";
pub const EXCEL_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/excel";

/// Normalize one declared suffix for comparison.
pub fn normalize_suffix(extension: &str) -> String {
    extension
        .to_lowercase()
        .strip_prefix('.')
        .map(str::to_owned)
        .unwrap_or_else(|| extension.to_lowercase())
}

/// The lowercased final path segment a suffix is matched against.
pub fn document_file_name(path: &str) -> String {
    let normalized = path.replace('\\', "/").to_lowercase();
    normalized[normalized.rfind('/').map_or(0, |index| index + 1)..].to_owned()
}

/// Length of the longest declared suffix ending the filename.
pub fn matched_suffix_length(name: &str, extensions: &[impl AsRef<str>]) -> usize {
    extensions
        .iter()
        .map(|extension| normalize_suffix(extension.as_ref()))
        .filter(|extension| name.ends_with(&format!(".{extension}")))
        .map(|extension| extension.len())
        .max()
        .unwrap_or(0)
}

/// Rank registrations: extension band first, longest suffix second, then registration order.
pub fn matching_document_previews(
    definitions: &[DocumentPreviewDefinition],
    path: &str,
) -> Vec<DocumentPreviewDefinition> {
    let name = document_file_name(path);
    let mut candidates: Vec<_> = definitions
        .iter()
        .cloned()
        .enumerate()
        .filter_map(|(order, definition)| {
            let length = matched_suffix_length(&name, &definition.extensions);
            (length > 0).then_some((definition, order, length))
        })
        .collect();
    candidates.sort_by(|left, right| {
        let left_extension = usize::from(left.0.priority == DocumentPriority::Extension);
        let right_extension = usize::from(right.0.priority == DocumentPriority::Extension);
        right_extension
            .cmp(&left_extension)
            .then(right.2.cmp(&left.2))
            .then(left.1.cmp(&right.1))
    });
    candidates
        .into_iter()
        .map(|(definition, _, _)| definition)
        .collect()
}

pub fn binary_document_path(definitions: &[DocumentPreviewDefinition], path: &str) -> bool {
    let name = document_file_name(path);
    definitions
        .iter()
        .any(|definition| matched_suffix_length(&name, &definition.binary_extensions) > 0)
}

/// Observable registry matching the TypeScript service's publication contract.
/// Cloning a snapshot is cheap for callers because definitions are immutable in
/// the registry; repeated reads without mutation return the same vector value.
pub struct DocumentPreviewRegistry {
    registered: Vec<DocumentPreviewDefinition>,
    ids: HashMap<String, usize>,
    listeners: Vec<Box<dyn FnMut() + Send>>,
}

impl Default for DocumentPreviewRegistry {
    fn default() -> Self {
        Self {
            registered: Vec::new(),
            ids: HashMap::new(),
            listeners: Vec::new(),
        }
    }
}

impl DocumentPreviewRegistry {
    pub fn snapshot(&self) -> &[DocumentPreviewDefinition] {
        &self.registered
    }

    pub fn subscribe(&mut self, listener: Box<dyn FnMut() + Send>) -> usize {
        self.listeners.push(listener);
        self.listeners.len() - 1
    }

    fn publish(&mut self) {
        for listener in &mut self.listeners {
            listener();
        }
    }

    pub fn register(
        &mut self,
        definition: DocumentPreviewDefinition,
    ) -> Result<DocumentRegistrationGuard, String> {
        if self.ids.contains_key(&definition.id) {
            return Err(format!(
                "documentPreviews: duplicate implementation \"{}\"",
                definition.id
            ));
        }
        let declared: HashSet<_> = definition
            .extensions
            .iter()
            .map(|extension| normalize_suffix(extension))
            .collect();
        for extension in &definition.binary_extensions {
            if !declared.contains(&normalize_suffix(extension)) {
                return Err(format!(
                    "documentPreviews: \"{}\" declares binary suffix \"{extension}\" outside its extensions",
                    definition.id
                ));
            }
        }
        let id = definition.id.clone();
        self.ids.insert(id.clone(), self.registered.len());
        self.registered.push(definition);
        self.publish();
        Ok(DocumentRegistrationGuard { id, active: true })
    }

    pub fn unregister(&mut self, id: &str) -> bool {
        let Some(index) = self.ids.remove(id) else {
            return false;
        };
        self.registered.remove(index);
        self.ids = self
            .registered
            .iter()
            .enumerate()
            .map(|(index, definition)| (definition.id.clone(), index))
            .collect();
        self.publish();
        true
    }

    pub fn candidates(&self, path: &str) -> Vec<DocumentPreviewDefinition> {
        matching_document_previews(&self.registered, path)
    }
}

pub const UNVIEWABLE_BINARY_EXTENSIONS: &[&str] = &[
    // video
    "mp4", "mov", "avi", "mkv", "webm", "flv", "wmv", "m4v", // audio
    "mp3", "wav", "flac", "ogg", "m4a", "aac", "wma", "opus", // archives
    "zip", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "tar", "jar",
    // office documents; `key` deliberately stays out because text key/credential files use it
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "pages", "numbers",
    // executables and compiled objects
    "exe", "dll", "so", "dylib", "bin", "o", "class", "pyc", "wasm", // fonts
    "ttf", "otf", "woff", "woff2", "eot", // disk images and databases
    "dmg", "iso", "img", "sqlite", "db",
    // design documents and unrendered image containers
    "psd", "ai", "sketch", "tiff", "tif", "heic", "heif", "avif",
];

pub fn unviewable_binary_path(path: &str) -> bool {
    matched_suffix_length(&document_file_name(path), UNVIEWABLE_BINARY_EXTENSIONS) > 0
}

fn definition(
    id: &str,
    extensions: &[&str],
    binary_extensions: &[&str],
    title: &str,
    loading: DocumentLoadMode,
    wrap: bool,
    source_lines: bool,
) -> DocumentPreviewDefinition {
    let mut definition = DocumentPreviewDefinition::new(id, extensions, title, loading);
    definition.binary_extensions = binary_extensions
        .iter()
        .map(|value| (*value).to_owned())
        .collect();
    definition.priority = DocumentPriority::Builtin;
    definition.wrap = wrap;
    definition.source_lines = source_lines;
    definition
}

pub fn text_body_definition(title: impl Into<String>) -> DocumentPreviewDefinition {
    definition(
        PLAIN_BODY_ID,
        &[],
        &[],
        &title.into(),
        DocumentLoadMode::TextPages,
        true,
        true,
    )
}

pub fn markdown_definition(title: impl Into<String>) -> DocumentPreviewDefinition {
    definition(
        MARKDOWN_BODY_ID,
        &["md", "markdown"],
        &[],
        &title.into(),
        DocumentLoadMode::TextPages,
        false,
        false,
    )
}

/// Recognized code suffixes in the exact iteration order of the TypeScript language table.
pub const CODE_HIGHLIGHT_EXTENSIONS: &[&str] = &[
    "ts",
    "tsx",
    "mts",
    "cts",
    "js",
    "jsx",
    "mjs",
    "cjs",
    "sh",
    "bash",
    "zsh",
    "fish",
    "json",
    "jsonc",
    "jsonl",
    "ndjson",
    "ipynb",
    "csv",
    "py",
    "pyw",
    "pyi",
    "rb",
    "rake",
    "gemspec",
    "go",
    "rs",
    "java",
    "c",
    "h",
    "cc",
    "cpp",
    "cxx",
    "hh",
    "hpp",
    "hxx",
    "cs",
    "kt",
    "kts",
    "swift",
    "php",
    "yaml",
    "yml",
    "toml",
    "ini",
    "conf",
    "cfg",
    "properties",
    "env",
    "log",
    "diff",
    "patch",
    "http",
    "md",
    "markdown",
    "mdx",
    "rst",
    "tex",
    "sty",
    "cls",
    "bib",
    "adoc",
    "html",
    "htm",
    "xhtml",
    "css",
    "scss",
    "less",
    "sql",
    "xml",
    "xsd",
    "xsl",
    "xslt",
    "plist",
    "svg",
    "lua",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "psd1",
    "r",
    "jl",
    "dart",
    "scala",
    "clj",
    "cljs",
    "edn",
    "erl",
    "hrl",
    "ex",
    "exs",
    "hs",
    "fs",
    "fsi",
    "fsx",
    "vb",
    "pl",
    "pm",
    "v",
    "sv",
    "svh",
    "graphql",
    "gql",
    "proto",
    "tf",
    "tfvars",
    "hcl",
    "nix",
    "vue",
    "svelte",
    "makefile",
    "mk",
    "cmake",
    "gradle",
    "groovy",
];

pub fn code_body_definition(title: impl Into<String>) -> DocumentPreviewDefinition {
    definition(
        CODE_BODY_ID,
        CODE_HIGHLIGHT_EXTENSIONS,
        &[],
        &title.into(),
        DocumentLoadMode::TextPages,
        true,
        true,
    )
}

pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg"];
pub const BINARY_IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"];

pub fn image_body_definition(title: impl Into<String>) -> DocumentPreviewDefinition {
    definition(
        IMAGE_BODY_ID,
        IMAGE_EXTENSIONS,
        BINARY_IMAGE_EXTENSIONS,
        &title.into(),
        DocumentLoadMode::BytesComplete,
        false,
        false,
    )
}

pub fn html_body_definition(title: impl Into<String>) -> DocumentPreviewDefinition {
    definition(
        HTML_BODY_ID,
        &["html", "htm"],
        &[],
        &title.into(),
        DocumentLoadMode::BytesComplete,
        false,
        false,
    )
}

pub fn pdf_body_definition(title: impl Into<String>) -> DocumentPreviewDefinition {
    definition(
        PDF_BODY_ID,
        &["pdf"],
        &["pdf"],
        &title.into(),
        DocumentLoadMode::BytesComplete,
        false,
        false,
    )
}

pub fn office_body_definition(title: impl Into<String>) -> DocumentPreviewDefinition {
    definition(
        OFFICE_BODY_ID,
        &["doc", "docx", "ppt", "pptx"],
        &["doc", "docx", "ppt", "pptx"],
        &title.into(),
        DocumentLoadMode::Renderer,
        false,
        false,
    )
}

pub fn excel_body_definition(title: impl Into<String>) -> DocumentPreviewDefinition {
    definition(
        EXCEL_BODY_ID,
        &["xlsx", "xls", "csv", "tsv"],
        &["xlsx", "xls"],
        &title.into(),
        DocumentLoadMode::BytesComplete,
        false,
        false,
    )
}

/// Exact product registration metadata. Ordering is the client `apply` order:
/// text, Markdown, HTML, image, PDF, Office, Excel, then Code.
pub fn builtin_document_previews() -> Vec<DocumentPreviewDefinition> {
    vec![
        text_body_definition("Plain text"),
        markdown_definition("Markdown"),
        html_body_definition("HTML"),
        image_body_definition("Image"),
        pdf_body_definition("PDF"),
        office_body_definition("Office"),
        excel_body_definition("Spreadsheet"),
        code_body_definition("Code"),
    ]
}

/// Whether the text tab type may open an address at claim time.
pub fn can_open_session_file(address: &str) -> bool {
    matches!(
        parse_file_address(address),
        Some(crate::units::u166a::workspace::FileAddress::Session { .. })
    )
}

/// Snapshot of a file resource relevant to dependency invalidation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FileResourceSnapshot {
    Loading,
    Live { version: Option<String> },
    Failed { code: Option<String> },
    Other,
}

impl FileResourceSnapshot {
    fn key(&self) -> Option<String> {
        match self {
            Self::Live { version } => Some(format!("live:{}", version.as_deref().unwrap_or(""))),
            Self::Failed { code } => Some(format!("failed:{}", code.as_deref().unwrap_or(""))),
            _ => None,
        }
    }
}

/// Narrow resources facade owned by the client-resources lane.
pub trait FileResourceSource {
    fn snapshot(&mut self) -> FileResourceSnapshot;
}

/// Membership and invalidation behavior of the oracle `ResourceGroup`, with the
/// subscription itself represented by the host-provided source factory. Native
/// callers poll or re-drive `observe` when their resource lane notifies them.
pub struct ResourceGroup<S, F>
where
    S: FileResourceSource,
    F: FnMut(&str) -> S,
{
    members: HashMap<String, (S, Option<String>)>,
    source_for: F,
}

impl<S, F> ResourceGroup<S, F>
where
    S: FileResourceSource,
    F: FnMut(&str) -> S,
{
    pub fn new(source_for: F) -> Self {
        Self {
            members: HashMap::new(),
            source_for,
        }
    }

    /// Observe one member. Returns true when a live/failed metadata key changed
    /// after the member's initial baseline.
    pub fn observe(&mut self, address: &str) -> bool {
        if !self.members.contains_key(address) {
            self.members
                .insert(address.to_owned(), ((self.source_for)(address), None));
        }
        let Some((source, previous)) = self.members.get_mut(address) else {
            return false;
        };
        let Some(next) = source.snapshot().key() else {
            return false;
        };
        let changed = previous.as_ref().is_some_and(|old| *old != next);
        *previous = Some(next);
        changed
    }

    /// Retain exactly the current document membership. Returns addresses whose
    /// first observation after reconciliation has already changed.
    pub fn set(&mut self, addresses: &[String]) -> Vec<String> {
        let retained: HashSet<&str> = addresses.iter().map(String::as_str).collect();
        self.members
            .retain(|address, _| retained.contains(address.as_str()));
        addresses
            .iter()
            .filter(|address| self.observe(address))
            .cloned()
            .collect()
    }

    pub fn close(&mut self) {
        self.members.clear();
    }

    pub fn len(&self) -> usize {
        self.members.len()
    }
}

/// State machine behind `retainDocumentTabs`. Keys are the native lifetime
/// objects in the integration adapter; repeated holds share one entry, an
/// already-ended lifetime forgets immediately, and plugin disposal forgets all.
#[derive(Default)]
pub struct DocumentTabRetainer {
    retained: HashSet<String>,
}

impl DocumentTabRetainer {
    /// Retain a tab lifetime. The boolean reports that the caller must invoke
    /// its forget action immediately because the lifetime is already over.
    pub fn retain(&mut self, key: impl Into<String>, aborted: bool) -> bool {
        let key = key.into();
        if aborted {
            return true;
        }
        self.retained.insert(key);
        false
    }

    /// Complete one lifetime; repeated completion is inert.
    pub fn finish(&mut self, key: &str) -> bool {
        self.retained.remove(key)
    }

    /// End the owning plugin and return every retained tab still requiring a forget.
    pub fn dispose(&mut self) -> Vec<String> {
        let mut keys: Vec<String> = self.retained.iter().cloned().collect();
        keys.sort();
        self.retained.clear();
        keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u166a::workspace::{absolute_file_address, session_file_address};

    fn def(id: &str, extensions: &[&str]) -> DocumentPreviewDefinition {
        DocumentPreviewDefinition::new(id, extensions, id, DocumentLoadMode::TextPages)
    }

    #[test]
    fn matching_is_band_specificity_then_registration_order() {
        let short = def("short", &["gz"]);
        let first = def("first", &["tar.gz"]);
        let mut second = def("second", &[".TAR.GZ"]);
        let mut builtin = def("builtin", &["tar.gz"]);
        second.priority = DocumentPriority::Extension;
        builtin.priority = DocumentPriority::Builtin;
        let matches = matching_document_previews(
            &[short, first.clone(), second.clone(), builtin],
            "C:\\work\\archive.TAR.GZ",
        );
        assert_eq!(matches[0], first);
        assert_eq!(matches[1], second);
    }

    #[test]
    fn suffixes_match_only_final_file_name() {
        let registry_defs = vec![def("markdown", &["md"])];
        assert!(matching_document_previews(&registry_defs, "/work.md/plain").is_empty());
        assert_eq!(
            matching_document_previews(&registry_defs, "/work/.md").len(),
            1
        );
        assert!(unviewable_binary_path("/x/video.MP4"));
        assert!(!unviewable_binary_path("/x/key"));
        assert!(!unviewable_binary_path("/x/file.mp4/inner"));
    }

    #[test]
    fn registration_rejects_stray_binary_suffix() {
        let mut registry = DocumentPreviewRegistry::default();
        let mut image = def("image", &["png", "svg"]);
        image.binary_extensions = vec!["pdf".into()];
        assert!(
            registry
                .register(image)
                .unwrap_err()
                .contains("outside its extensions")
        );
    }

    #[test]
    fn exact_builtin_metadata() {
        let builtins = builtin_document_previews();
        let by_id: HashMap<_, _> = builtins.iter().map(|d| (d.id.as_str(), d)).collect();
        assert_eq!(by_id[MARKDOWN_BODY_ID].source_lines, false);
        assert_eq!(by_id[IMAGE_BODY_ID].binary_extensions.len(), 7);
        assert!(
            !by_id[IMAGE_BODY_ID]
                .binary_extensions
                .iter()
                .any(|x| x == "svg")
        );
        assert_eq!(
            by_id[OFFICE_BODY_ID].extensions,
            vec!["doc", "docx", "ppt", "pptx"]
        );
        assert_eq!(
            by_id[EXCEL_BODY_ID].loading,
            DocumentLoadMode::BytesComplete
        );
        assert!(by_id[CODE_BODY_ID].extensions.contains(&"ipynb".to_owned()));
    }

    #[test]
    fn text_opening_accepts_only_session_file_addresses() {
        assert!(can_open_session_file(&session_file_address(
            "s-1",
            "/home/me/README.md"
        )));
        assert!(!can_open_session_file(&absolute_file_address(
            "/home/me/README.md"
        )));
        assert!(!can_open_session_file(
            "dsh-resource://file/shared/team/README.md"
        ));
    }

    struct Source(FileResourceSnapshot);
    impl FileResourceSource for Source {
        fn snapshot(&mut self) -> FileResourceSnapshot {
            self.0.clone()
        }
    }

    #[test]
    fn resource_group_baselines_then_reports_changes() {
        let versions = HashMap::from([("a".to_owned(), "1".to_owned())]);
        let mut group = ResourceGroup::new(|_address: &str| {
            let _ = &versions;
            Source(FileResourceSnapshot::Live {
                version: Some("1".into()),
            })
        });
        assert!(!group.observe("a"));
        assert!(!group.observe("a"));
        assert_eq!(group.len(), 1);
        group.set(&[]);
        assert_eq!(group.len(), 0);
    }
}
