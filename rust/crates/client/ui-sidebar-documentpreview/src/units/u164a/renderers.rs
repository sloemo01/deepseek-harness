//! Built-in renderer identities, registration metadata, and language tables.

use crate::units::u164a::document::{DocumentLoadMode, DocumentPreviewDefinition};

pub const PLAIN_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/text";
pub const MARKDOWN_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/markdown";
pub const HTML_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/html";
pub const IMAGE_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/image";
pub const PDF_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/pdf";
pub const OFFICE_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/office";
pub const EXCEL_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/excel";
pub const CODE_BODY_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-documentpreview/code";

pub const IMAGE_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg"];
pub const BINARY_IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"];
pub const OFFICE_EXTENSIONS: [&str; 4] = ["doc", "docx", "ppt", "pptx"];
pub const EXCEL_EXTENSIONS: [&str; 4] = ["xlsx", "xls", "csv", "tsv"];
pub const EXCEL_BINARY_EXTENSIONS: [&str; 2] = ["xlsx", "xls"];

/// Every filename suffix claimed by the built-in syntax-highlighting Code preview.
/// The order and membership mirror `@deepseek-ai/dsh-util-code-language`.
pub const CODE_HIGHLIGHT_EXTENSIONS: [&str; 115] = [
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

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

fn definition(
    id: &str,
    extensions: Vec<String>,
    binary_extensions: Option<Vec<String>>,
    title: String,
    loading: DocumentLoadMode,
    wrap: bool,
    source_lines: Option<bool>,
) -> DocumentPreviewDefinition {
    DocumentPreviewDefinition {
        id: id.into(),
        extensions,
        binary_extensions,
        builtin: true,
        title,
        loading,
        wrap: Some(wrap),
        source_lines,
    }
}

pub fn text_body_definition(title: String) -> DocumentPreviewDefinition {
    let mut result = definition(
        PLAIN_BODY_ID,
        Vec::new(),
        None,
        title,
        DocumentLoadMode::TextPages,
        true,
        Some(true),
    );
    // The source uses presence/absence of `wrap`; plain text explicitly consumes it.
    result.wrap = Some(true);
    result
}

pub fn markdown_definition(title: String) -> DocumentPreviewDefinition {
    definition(
        MARKDOWN_BODY_ID,
        strings(&["md", "markdown"]),
        None,
        title,
        DocumentLoadMode::TextPages,
        false,
        None,
    )
}

pub fn html_body_definition(title: String) -> DocumentPreviewDefinition {
    definition(
        HTML_BODY_ID,
        strings(&["html", "htm"]),
        None,
        title,
        DocumentLoadMode::BytesComplete,
        false,
        None,
    )
}

pub fn image_body_definition(title: String) -> DocumentPreviewDefinition {
    definition(
        IMAGE_BODY_ID,
        strings(&IMAGE_EXTENSIONS),
        Some(strings(&BINARY_IMAGE_EXTENSIONS)),
        title,
        DocumentLoadMode::BytesComplete,
        false,
        None,
    )
}

pub fn pdf_body_definition(title: String) -> DocumentPreviewDefinition {
    definition(
        PDF_BODY_ID,
        strings(&["pdf"]),
        Some(strings(&["pdf"])),
        title,
        DocumentLoadMode::BytesComplete,
        false,
        None,
    )
}

pub fn office_body_definition(title: String) -> DocumentPreviewDefinition {
    definition(
        OFFICE_BODY_ID,
        strings(&OFFICE_EXTENSIONS),
        Some(strings(&OFFICE_EXTENSIONS)),
        title,
        DocumentLoadMode::Renderer,
        false,
        None,
    )
}

pub fn excel_body_definition(title: String) -> DocumentPreviewDefinition {
    definition(
        EXCEL_BODY_ID,
        strings(&EXCEL_EXTENSIONS),
        Some(strings(&EXCEL_BINARY_EXTENSIONS)),
        title,
        DocumentLoadMode::BytesComplete,
        false,
        None,
    )
}

pub fn code_body_definition(title: String) -> DocumentPreviewDefinition {
    definition(
        CODE_BODY_ID,
        strings(&CODE_HIGHLIGHT_EXTENSIONS),
        None,
        title,
        DocumentLoadMode::TextPages,
        true,
        Some(true),
    )
}

/// Every product registration in the same registration order as `client/index.ts`.
pub fn builtin_definitions(viewer_text: String) -> Vec<DocumentPreviewDefinition> {
    vec![
        text_body_definition(viewer_text.clone()),
        markdown_definition("Markdown".into()),
        html_body_definition("HTML".into()),
        image_body_definition("Image".into()),
        pdf_body_definition("PDF".into()),
        office_body_definition("Office".into()),
        excel_body_definition("Spreadsheet".into()),
        code_body_definition("Code".into()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u164a::document::{DocumentPreviewRegistry, matching_document_previews};

    #[test]
    fn exact_registration_suffixes_and_modes() {
        assert_eq!(image_body_definition("Image".into()).extensions.len(), 8);
        assert_eq!(
            office_body_definition("Office".into()).loading,
            DocumentLoadMode::Renderer
        );
        assert!(
            code_body_definition("Code".into())
                .extensions
                .contains(&"tsx".into())
        );
        assert!(
            code_body_definition("Code".into())
                .extensions
                .contains(&"csv".into())
        );
    }

    #[test]
    fn specialized_builtin_order_puts_excel_before_code_for_csv() {
        let definitions = builtin_definitions("Plain text".into());
        let candidates = matching_document_previews(&definitions, "book.csv");
        assert_eq!(candidates[0].id, EXCEL_BODY_ID);
        assert_eq!(candidates[1].id, CODE_BODY_ID);
    }

    #[test]
    fn empty_plain_extensions_do_not_match_but_can_be_appended_as_fallback() {
        let registry = DocumentPreviewRegistry::new();
        let _dispose = registry
            .register(text_body_definition("Plain text".into()))
            .unwrap();
        assert!(registry.candidates("notes.md").is_empty());
    }
}
