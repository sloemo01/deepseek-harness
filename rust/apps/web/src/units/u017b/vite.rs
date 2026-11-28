//! Native model of the deterministic build behavior in `apps/web/vite.config.ts`.
//!
//! Rust does not embed Vite. This module preserves the configuration's pure
//! naming, chunking, HTML, define, validation, and preview-page state machine so
//! the native build pipeline can execute the same decisions exactly.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::katex::WebBuildError;

/// Vite plugin identities in exact config order. `react` and product isolation
/// are external/plugin-array positions retained as names for native orchestration.
pub const REJECT_STANDALONE_SERVE_PLUGIN: &str = "dsh-reject-standalone-web-serve";
pub const CLIENT_DOCUMENT_TITLE_PLUGIN: &str = "dsh-client-document-title";
pub const BRAND_FONT_LICENSE_PLUGIN: &str = "dsh-brand-font-license";
pub const EMIT_PREVIEW_PAGE_PLUGIN: &str = "dsh-emit-preview-page";

pub const WEB_BUILD_PLUGIN_ORDER: &[&str] = &[
    REJECT_STANDALONE_SERVE_PLUGIN,
    CLIENT_DOCUMENT_TITLE_PLUGIN,
    BRAND_FONT_LICENSE_PLUGIN,
    "dsh-katex-woff2-fonts",
    "vite:react",
    EMIT_PREVIEW_PAGE_PLUGIN,
    "dsh-product-web-chunk-inputs",
    "dsh-product-web-bundle-isolation",
];

/// Top-level build facts from the default export.
pub const WEB_BUILD_BASE: &str = "./";
pub const WEB_BUILD_TARGET: &str = "es2022";
pub const WEB_BUILD_SOURCEMAP: bool = true;
pub const INDEX_INPUT: &str = "apps/web/index.html";
pub const BOOTSTRAP_INPUT: &str = "apps/web/src/preview.ts";

/// Exact standalone-server rejection.
pub const STANDALONE_ERROR: &str = "apps/web is not a standalone application: bare Vite cannot inject window.__DSH_BOOT__. From a repository checkout, run `pnpm dsh web`; an installed package uses `dsh web`. For client-plugin HMR, run `pnpm run dev:web`, which starts `dsh web` and the rebuild watchers together.";
/// Initial document title in the checked-in index page.
pub const DEFAULT_CLIENT_TITLE: &str = "DSH Local Build";
/// Asset emitted beside the bundled brand font.
pub const BRAND_FONT_LICENSE_OUTPUT: &str = "assets/fonts/Montserrat-OFL.txt";
/// Repository source of that redistribution license.
pub const BRAND_FONT_LICENSE_SOURCE: &str =
    "packages/client/ui-theme/src/styles/Montserrat-OFL.txt";
/// Worker preview entry chunk pattern.
pub const PREVIEW_ENTRY_FILE_NAMES: &str = "preview/[name]-[hash].js";
/// Ordinary entry chunk pattern.
pub const ASSET_ENTRY_FILE_NAMES: &str = "assets/[name]-[hash].js";
/// Lazy shiki grammar chunk pattern.
pub const LANGUAGE_CHUNK_FILE_NAMES: &str = "assets/langs/[name]-[hash].js";
/// Font asset pattern.
pub const FONT_ASSET_FILE_NAMES: &str = "assets/fonts/[name]-[hash][extname]";
/// Ordinary asset pattern.
pub const ORDINARY_ASSET_FILE_NAMES: &str = "assets/[name]-[hash][extname]";

/// Escape build-time text before placing it in the HTML title element.
pub fn escape_html_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Project one title into the initial HTML document with JavaScript's
/// first-occurrence `String.replace` semantics.
pub fn transform_index_html_title(html: &str, escaped_title: &str) -> String {
    html.replacen(
        "<title>DSH Local Build</title>",
        &format!("<title>{escaped_title}</title>"),
        1,
    )
}

/// Resolve the document title exactly as `clientDocumentTitle` does.
pub fn client_document_title(environment_title: Option<&str>) -> String {
    escape_html_text(environment_title.unwrap_or(DEFAULT_CLIENT_TITLE))
}

/// Asset emitted by the brand-font license plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmittedAsset {
    pub file_name: &'static str,
    pub source: Vec<u8>,
}

/// Read the redistribution license exactly as the `generateBundle` hook does.
pub fn brand_font_license_asset(repository_root: &Path) -> Result<EmittedAsset, WebBuildError> {
    let path = repository_root.join(BRAND_FONT_LICENSE_SOURCE);
    let source = fs::read(&path).map_err(|error| {
        WebBuildError(format!(
            "vite: cannot read brand font license {}: {error}",
            path.display()
        ))
    })?;
    Ok(EmittedAsset {
        file_name: BRAND_FONT_LICENSE_OUTPUT,
        source,
    })
}

/// Vite dev/preview serve commands are rejected before the shell can run without
/// a boot manifest.
pub fn reject_standalone_serve(command: &str) -> Result<(), WebBuildError> {
    if command == "serve" {
        Err(WebBuildError(STANDALONE_ERROR.into()))
    } else {
        Ok(())
    }
}

fn resolve_output_directory(root: &str, out_dir: &str) -> PathBuf {
    let out = Path::new(out_dir);
    if out.is_absolute() {
        out.to_path_buf()
    } else {
        Path::new(root).join(out)
    }
}

/// Minimal chunk facts consumed by the preview-page plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewChunk {
    pub item_type: &'static str,
    pub is_entry: bool,
    pub name: String,
    pub file_name: String,
}

/// Native state machine for the `dsh-emit-preview-page` Vite plugin.
#[derive(Clone, Debug, Default)]
pub struct EmitPreviewPage {
    bootstrap_file: Option<String>,
    write: bool,
    written: bool,
    output_directory: PathBuf,
}

impl EmitPreviewPage {
    pub fn new() -> Self {
        Self {
            write: true,
            ..Self::default()
        }
    }

    pub fn config_resolved(&mut self, root: &str, out_dir: &str, write: bool) {
        self.write = write;
        self.output_directory = resolve_output_directory(root, out_dir);
    }

    pub fn build_start(&mut self) {
        self.bootstrap_file = None;
        self.written = false;
    }

    /// Capture the emitted bootstrap entry. As in the TypeScript loop, the last
    /// matching chunk wins if a malformed bundle contains more than one.
    pub fn generate_bundle(&mut self, chunks: &[PreviewChunk]) -> Result<(), WebBuildError> {
        if !self.write {
            return Ok(());
        }
        for item in chunks {
            if item.item_type == "chunk" && item.is_entry && item.name == "bootstrap" {
                self.bootstrap_file = Some(item.file_name.clone());
            }
        }
        if self.bootstrap_file.is_none() {
            return Err(WebBuildError(
                "vite: preview bootstrap entry missing from the bundle".into(),
            ));
        }
        Ok(())
    }

    pub fn write_bundle(&mut self) {
        self.written = true;
    }

    /// Emit `preview.html` beside `index.html` after the bundle is written.
    /// Returns whether a preview page was emitted.
    pub fn close_bundle(&self) -> Result<bool, WebBuildError> {
        if !self.write || !self.written || self.bootstrap_file.is_none() {
            return Ok(false);
        }
        let bootstrap_file = self
            .bootstrap_file
            .as_ref()
            .expect("checked by the early return");
        let index_path = self.output_directory.join("index.html");
        let page = fs::read_to_string(&index_path).map_err(|error| {
            WebBuildError(format!(
                "vite: cannot read {}: {error}",
                index_path.display()
            ))
        })?;
        let Some(anchor) = page.find("<script type=\"module\"") else {
            return Err(WebBuildError(
                "vite: built index.html lost its module entry tag".into(),
            ));
        };
        let tag =
            format!("<script type=\"module\" crossorigin src=\"./{bootstrap_file}\"></script>");
        let preview = format!("{}{}{}", &page[..anchor], tag, &page[anchor..]);
        fs::write(self.output_directory.join("preview.html"), preview).map_err(|error| {
            WebBuildError(format!(
                "vite: cannot write {}: {error}",
                self.output_directory.join("preview.html").display()
            ))
        })?;
        Ok(true)
    }
}

/// Vendor packages routed to the stable vendor chunk, in source declaration order.
pub const VENDOR_PACKAGES: &[&str] = &[
    "katex",
    "shiki",
    "mdast-util-from-markdown",
    "mdast-util-gfm",
    "mdast-util-math",
    "micromark-core-commonmark",
    "micromark-extension-gfm",
    "micromark-extension-math",
    "micromark-factory-space",
    "micromark-util-character",
    "micromark-util-classify-character",
    "micromark-util-sanitize-uri",
    "micromark-util-symbol",
    "micromark-util-types",
];

/// Boot grammars statically imported by the initial highlight path.
pub const BOOT_GRAMMAR_FILES: &[&str] = &[
    "dist/typescript.mjs",
    "dist/shellscript.mjs",
    "dist/json.mjs",
];

/// Font asset extensions routed to `assets/fonts/`.
pub const FONT_EXTENSIONS: &[&str] = &[".woff2", ".woff", ".ttf"];

/// npm package name of a resolved module id: the segment after the last
/// `node_modules/`. pnpm nests the real package under an inner node_modules.
pub fn npm_package_of(id: &str) -> Option<String> {
    let (_, tail) = id.rsplit_once("/node_modules/")?;
    let mut segments = tail.split('/');
    let first = segments.next().unwrap_or("");
    let second = segments.next();
    if first.starts_with('.') {
        return None;
    }
    if first.starts_with('@') {
        return second.map(|second| format!("{first}/{second}"));
    }
    if first.is_empty() {
        None
    } else {
        Some(first.to_owned())
    }
}

/// Manual chunk selection exactly mirroring the Vite output callback.
pub fn manual_chunk(id: &str) -> Option<&'static str> {
    let package = npm_package_of(id)?;
    if package == "@shikijs/langs" {
        return BOOT_GRAMMAR_FILES
            .iter()
            .any(|file| id.ends_with(&format!("/{file}")))
            .then_some("vendor");
    }
    VENDOR_PACKAGES
        .iter()
        .any(|vendor| *vendor == package)
        .then_some("vendor")
}

/// Rollup `entryFileNames` selection.
pub fn entry_file_name(chunk_name: &str) -> &'static str {
    if chunk_name == "bootstrap" {
        PREVIEW_ENTRY_FILE_NAMES
    } else {
        ASSET_ENTRY_FILE_NAMES
    }
}

/// Rollup `chunkFileNames` selection. `module_ids` are the chunk's member module ids.
pub fn chunk_file_name(chunk_name: &str, module_ids: &[&str]) -> &'static str {
    if chunk_name == "index" || chunk_name == "vendor" {
        return ASSET_ENTRY_FILE_NAMES;
    }
    if module_ids
        .iter()
        .any(|id| id.contains("/node_modules/@shikijs/langs/"))
    {
        LANGUAGE_CHUNK_FILE_NAMES
    } else {
        ASSET_ENTRY_FILE_NAMES
    }
}

/// Rollup `assetFileNames` selection.
pub fn asset_file_name(names: &[&str]) -> &'static str {
    let file_name = names.first().copied().unwrap_or("");
    if FONT_EXTENSIONS
        .iter()
        .any(|extension| file_name.ends_with(extension))
    {
        FONT_ASSET_FILE_NAMES
    } else {
        ORDINARY_ASSET_FILE_NAMES
    }
}

/// Deterministic bundler substitutions for public client build variables.
///
/// Pair order is significant for diagnostics: the empty object fallback is
/// first, followed by sorted `DSH_CLIENT_*` exact substitutions.
pub fn client_build_environment_defines<I, K, V>(environment: I) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    let mut public = BTreeMap::new();
    for (name, value) in environment {
        let name = name.as_ref();
        if name.starts_with("DSH_CLIENT_") {
            public.insert(name.to_owned(), value.as_ref().to_owned());
        }
    }
    let mut defines = vec![("process.env".to_owned(), "{}".to_owned())];
    for (name, value) in public {
        let encoded = dsh_prelude::serde_json::to_string(&value).expect("strings serialize");
        defines.push((format!("process.env.{name}"), encoded));
    }
    defines
}

/// Complete static `define` table appended by the Web config.
pub fn web_build_defines<I, K, V>(environment: I) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    let mut defines = client_build_environment_defines(environment);
    defines.extend([
        ("process.versions.node".into(), "\"0.0.0\"".into()),
        ("process.execArgv".into(), "[]".into()),
        ("process.platform".into(), "\"browser\"".into()),
        ("process.env.CORDIS_SHARED".into(), "undefined".into()),
    ]);
    defines
}

/// Static resolve configuration facts represented by the native build.
pub const RESOLVE_DEDUPE: &[&str] = &["react", "react-dom"];
pub const NODE_MODULE_ALIAS_FIND: &str = "^node:module$";
pub const NODE_MODULE_ALIAS_REPLACEMENT: &str = "apps/web/src/node-module-stub.ts";

/// Resolve a path relative to `vite.config.ts` with the same lexical `new URL`
/// behavior used by the TypeScript `src()` helper.
pub fn web_config_relative_path(config_directory: &Path, relative: &str) -> PathBuf {
    let mut output = config_directory.to_path_buf();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                output.pop();
            }
            part => output.push(part),
        }
    }
    output
}

/// Platform-neutral projection of the exported Vite configuration's stable facts.
#[derive(Clone, Debug, PartialEq)]
pub struct WebViteConfig {
    pub base: &'static str,
    pub target: &'static str,
    pub sourcemap: bool,
    pub plugin_order: &'static [&'static str],
    pub index_input: &'static str,
    pub bootstrap_input: &'static str,
    pub worker_entry_file_names: &'static str,
    pub resolve_dedupe: &'static [&'static str],
    pub node_module_alias_find: &'static str,
    pub node_module_alias_replacement: &'static str,
    pub defines: Vec<(String, String)>,
}

/// Construct the deterministic configuration projection for one process environment.
pub fn web_vite_config<I, K, V>(environment: I) -> WebViteConfig
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    WebViteConfig {
        base: WEB_BUILD_BASE,
        target: WEB_BUILD_TARGET,
        sourcemap: WEB_BUILD_SOURCEMAP,
        plugin_order: WEB_BUILD_PLUGIN_ORDER,
        index_input: INDEX_INPUT,
        bootstrap_input: BOOTSTRAP_INPUT,
        worker_entry_file_names: PREVIEW_ENTRY_FILE_NAMES,
        resolve_dedupe: RESOLVE_DEDUPE,
        node_module_alias_find: NODE_MODULE_ALIAS_FIND,
        node_module_alias_replacement: NODE_MODULE_ALIAS_REPLACEMENT,
        defines: web_build_defines(environment),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn escapes_and_replaces_only_the_stock_title() {
        assert_eq!(escape_html_text("A&B<>"), "A&amp;B&lt;&gt;");
        let html = "<title>DSH Local Build</title><title>DSH Local Build</title>";
        assert_eq!(
            transform_index_html_title(html, "X"),
            "<title>X</title><title>DSH Local Build</title>"
        );
    }

    #[test]
    fn npm_package_names_follow_the_last_node_modules_segment() {
        assert_eq!(
            npm_package_of("/x/node_modules/katex/dist/katex.css").as_deref(),
            Some("katex")
        );
        assert_eq!(
            npm_package_of("/x/node_modules/.pnpm/a/node_modules/@scope/pkg/lib.js").as_deref(),
            Some("@scope/pkg")
        );
        assert_eq!(npm_package_of("/x/src/index.js"), None);
        assert_eq!(npm_package_of("/x/node_modules/.pnpm/store"), None);
    }

    #[test]
    fn chunk_and_asset_routing_is_exact() {
        assert_eq!(entry_file_name("bootstrap"), "preview/[name]-[hash].js");
        assert_eq!(entry_file_name("index"), "assets/[name]-[hash].js");
        assert_eq!(
            chunk_file_name("langs", &["/x/node_modules/@shikijs/langs/dist/python.mjs"]),
            "assets/langs/[name]-[hash].js"
        );
        assert_eq!(chunk_file_name("vendor", &[]), "assets/[name]-[hash].js");
        assert_eq!(
            asset_file_name(&["KaTeX_AMS-Regular.woff2"]),
            "assets/fonts/[name]-[hash][extname]"
        );
        assert_eq!(
            asset_file_name(&["style.css"]),
            "assets/[name]-[hash][extname]"
        );
        assert_eq!(
            manual_chunk("/x/node_modules/katex/dist/katex.mjs"),
            Some("vendor")
        );
        assert_eq!(
            manual_chunk("/x/node_modules/@shikijs/langs/dist/typescript.mjs"),
            Some("vendor")
        );
        assert_eq!(
            manual_chunk("/x/node_modules/@shikijs/langs/dist/python.mjs"),
            None
        );
    }

    #[test]
    fn defines_are_deterministic_and_fixed_values_match() {
        let defines = web_build_defines([
            ("DSH_CLIENT_TITLE", "A&B"),
            ("OTHER", "no"),
            ("DSH_CLIENT_VERSION", "1.2.3"),
        ]);
        assert_eq!(defines[0], ("process.env".into(), "{}".into()));
        assert!(defines.contains(&("process.env.DSH_CLIENT_TITLE".into(), "\"A&B\"".into())));
        assert!(defines.contains(&("process.platform".into(), "\"browser\"".into())));
        assert!(!defines.iter().any(|(name, _)| name == "process.env.OTHER"));
    }

    #[test]
    fn preview_page_state_machine_splices_bootstrap_before_the_entry() {
        let directory =
            std::env::temp_dir().join(format!("dsh-preview-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("index.html"),
            "<html><script type=\"module\" crossorigin src=\"./assets/index.js\"></script></html>",
        )
        .unwrap();
        let mut plugin = EmitPreviewPage::new();
        plugin.config_resolved(directory.to_str().unwrap(), ".", true);
        plugin.build_start();
        plugin
            .generate_bundle(&[PreviewChunk {
                item_type: "chunk",
                is_entry: true,
                name: "bootstrap".into(),
                file_name: "preview/bootstrap-abc.js".into(),
            }])
            .unwrap();
        plugin.write_bundle();
        assert_eq!(plugin.close_bundle().unwrap(), true);
        let page = fs::read_to_string(directory.join("preview.html")).unwrap();
        assert!(page.contains("<script type=\"module\" crossorigin src=\"./preview/bootstrap-abc.js\"></script><script type=\"module\""));
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn missing_bootstrap_and_serve_fail_loudly() {
        let mut plugin = EmitPreviewPage::new();
        assert_eq!(
            plugin.generate_bundle(&[]).unwrap_err().to_string(),
            "vite: preview bootstrap entry missing from the bundle"
        );
        assert_eq!(
            reject_standalone_serve("serve").unwrap_err().to_string(),
            STANDALONE_ERROR
        );
        writeln!(std::io::sink(), "").unwrap();
    }
}
