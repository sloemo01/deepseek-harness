//! File-extension preview registrations and unviewable binary suffixes.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum DocumentLoadMode {
    #[default]
    TextPages,
    BytesComplete,
    Renderer,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DocumentPriority {
    Builtin,
    #[default]
    Extension,
}

/// One renderer implementation, independent of its component registration.
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentPreviewDefinition {
    pub id: String,
    /// File suffixes without a leading dot; compound suffixes are accepted.
    pub extensions: Vec<String>,
    /// Matching suffixes whose bytes are not readable text.
    pub binary_extensions: Vec<String>,
    pub priority: DocumentPriority,
    /// English implementation label at registration time. Localization happens
    /// in the toolbar by renderer id for product implementations.
    pub title: String,
    pub loading: DocumentLoadMode,
    pub wrap: bool,
    pub source_lines: bool,
}

impl DocumentPreviewDefinition {
    pub fn new(
        id: impl Into<String>,
        extensions: &[&str],
        title: impl Into<String>,
        loading: DocumentLoadMode,
    ) -> Self {
        Self {
            id: id.into(),
            extensions: extensions.iter().map(|s| (*s).to_owned()).collect(),
            binary_extensions: vec![],
            priority: DocumentPriority::Extension,
            title: title.into(),
            loading,
            wrap: false,
            source_lines: false,
        }
    }
}

pub fn normalize_suffix(extension: &str) -> String {
    extension
        .strip_prefix('.')
        .unwrap_or(extension)
        .to_lowercase()
}

pub fn document_file_name(path: &str) -> String {
    let normalized = path.replace('\\', "/").to_lowercase();
    normalized
        .rsplit('/')
        .next()
        .unwrap_or(&normalized)
        .to_owned()
}

pub fn matched_suffix_length(name: &str, extensions: &[String]) -> usize {
    extensions
        .iter()
        .map(|s| normalize_suffix(s))
        .filter(|extension| !extension.is_empty() && name.ends_with(&format!(".{extension}")))
        .map(|extension| extension.len())
        .max()
        .unwrap_or(0)
}

/// Matching implementations: external implementations first, then longest
/// suffix, then registration order. `priority == Builtin` loses to extension.
pub fn matching_document_previews(
    definitions: &[DocumentPreviewDefinition],
    path: &str,
) -> Vec<DocumentPreviewDefinition> {
    let name = document_file_name(path);
    let mut candidates: Vec<_> = definitions
        .iter()
        .enumerate()
        .filter_map(|(order, definition)| {
            let length = matched_suffix_length(&name, &definition.extensions);
            (length > 0).then(|| {
                (
                    definition.clone(),
                    order,
                    usize::from(definition.priority == DocumentPriority::Extension),
                    length,
                )
            })
        })
        .collect();
    candidates.sort_by(|left, right| {
        right
            .2
            .cmp(&left.2)
            .then(right.3.cmp(&left.3))
            .then(left.1.cmp(&right.1))
    });
    candidates
        .into_iter()
        .map(|(definition, _, _, _)| definition)
        .collect()
}

pub fn binary_document_path(definitions: &[DocumentPreviewDefinition], path: &str) -> bool {
    let name = document_file_name(path);
    definitions
        .iter()
        .any(|definition| matched_suffix_length(&name, &definition.binary_extensions) > 0)
}

/// Observable registration surface. Registration order is preserved in the
/// snapshot; duplicate live implementation ids and binary suffixes outside the
/// implementation's declared extensions fail loudly.
#[derive(Clone, Debug, Default)]
pub struct DocumentPreviewRegistry {
    registered: Vec<DocumentPreviewDefinition>,
    ids: HashMap<String, usize>,
}

impl DocumentPreviewRegistry {
    pub fn snapshot(&self) -> &[DocumentPreviewDefinition] {
        &self.registered
    }

    pub fn register(
        &mut self,
        definition: DocumentPreviewDefinition,
    ) -> Result<RegistrationGuard, String> {
        if self.ids.contains_key(&definition.id) {
            return Err(format!(
                "documentPreviews: duplicate implementation \"{}\"",
                definition.id
            ));
        }
        let declared: std::collections::HashSet<_> = definition
            .extensions
            .iter()
            .map(|s| normalize_suffix(s))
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
        Ok(RegistrationGuard { id, active: true })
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
            .map(|(i, d)| (d.id.clone(), i))
            .collect();
        true
    }

    pub fn candidates(&self, path: &str) -> Vec<DocumentPreviewDefinition> {
        matching_document_previews(&self.registered, path)
    }
}

/// Idempotent registration disposer. Integration calls `dispose` with the
/// registry it came from; repeated disposal is a no-op.
pub struct RegistrationGuard {
    id: String,
    active: bool,
}

impl RegistrationGuard {
    pub fn dispose(&mut self, registry: &mut DocumentPreviewRegistry) {
        if self.active {
            self.active = false;
            registry.unregister(&self.id);
        }
    }
}

pub const UNVIEWABLE_BINARY_EXTENSIONS: &[&str] = &[
    "mp4", "mov", "avi", "mkv", "webm", "flv", "wmv", "m4v", "mp3", "wav", "flac", "ogg", "m4a",
    "aac", "wma", "opus", "zip", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "tar", "jar", "doc",
    "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "pages", "numbers", "exe", "dll",
    "so", "dylib", "bin", "o", "class", "pyc", "wasm", "ttf", "otf", "woff", "woff2", "eot", "dmg",
    "iso", "img", "sqlite", "db", "psd", "ai", "sketch", "tiff", "tif", "heic", "heif", "avif",
];

pub fn unviewable_binary_path(path: &str) -> bool {
    let name = document_file_name(path);
    UNVIEWABLE_BINARY_EXTENSIONS
        .iter()
        .any(|extension| name.ends_with(&format!(".{extension}")))
}

/// Built-in registrations corresponding to this package's product viewers.
pub fn builtin_document_previews() -> Vec<DocumentPreviewDefinition> {
    let mut text = DocumentPreviewDefinition::new(
        "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/text",
        &[],
        "Plain text",
        DocumentLoadMode::TextPages,
    );
    text.priority = DocumentPriority::Builtin;
    text.wrap = true;
    text.source_lines = true;
    let mut markdown = DocumentPreviewDefinition::new(
        "markdown",
        &["md", "markdown"],
        "Markdown",
        DocumentLoadMode::TextPages,
    );
    markdown.priority = DocumentPriority::Builtin;
    markdown.wrap = false;
    markdown.source_lines = true;
    let mut code = DocumentPreviewDefinition::new(
        "code",
        &[
            "rs", "ts", "tsx", "js", "jsx", "json", "py", "css", "html", "xml", "yaml", "yml",
            "toml", "sh", "c", "cc", "cpp", "h", "hpp", "java", "go", "rb", "php", "sql",
        ],
        "Code",
        DocumentLoadMode::TextPages,
    );
    code.priority = DocumentPriority::Builtin;
    code.wrap = true;
    code.source_lines = true;
    let mut image = DocumentPreviewDefinition::new(
        "image",
        &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico"],
        "Image",
        DocumentLoadMode::BytesComplete,
    );
    image.binary_extensions = image.extensions.clone();
    image.priority = DocumentPriority::Builtin;
    let mut excel = DocumentPreviewDefinition::new(
        "excel",
        &["csv", "tsv", "xls", "xlsx"],
        "Spreadsheet",
        DocumentLoadMode::BytesComplete,
    );
    excel.binary_extensions = vec!["xls".into(), "xlsx".into()];
    excel.priority = DocumentPriority::Builtin;
    let mut pdf = DocumentPreviewDefinition::new(
        "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/pdf",
        &["pdf"],
        "PDF",
        DocumentLoadMode::BytesComplete,
    );
    pdf.binary_extensions = pdf.extensions.clone();
    pdf.priority = DocumentPriority::Builtin;
    let mut office = DocumentPreviewDefinition::new(
        "office",
        &["doc", "docx", "ppt", "pptx", "odt", "odp"],
        "Office",
        DocumentLoadMode::Renderer,
    );
    office.binary_extensions = office.extensions.clone();
    office.priority = DocumentPriority::Builtin;
    let mut html = DocumentPreviewDefinition::new(
        "html",
        &["html", "htm"],
        "HTML",
        DocumentLoadMode::BytesComplete,
    );
    html.priority = DocumentPriority::Builtin;
    vec![markdown, code, image, excel, pdf, office, html, text]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_compound_suffix_wins_inside_extension_band() {
        let mut a =
            DocumentPreviewDefinition::new("gz", &["gz"], "gz", DocumentLoadMode::TextPages);
        a.priority = DocumentPriority::Extension;
        let mut b =
            DocumentPreviewDefinition::new("tar", &["tar.gz"], "tar", DocumentLoadMode::TextPages);
        b.priority = DocumentPriority::Extension;
        let matches = matching_document_previews(&[a, b], "/x/ARCHIVE.TAR.GZ");
        assert_eq!(matches[0].id, "tar");
    }

    #[test]
    fn binary_registration_must_be_declared() {
        let mut registry = DocumentPreviewRegistry::default();
        let mut def =
            DocumentPreviewDefinition::new("x", &["bin"], "x", DocumentLoadMode::BytesComplete);
        def.binary_extensions = vec!["dat".into()];
        assert!(registry.register(def).is_err());
    }
}
