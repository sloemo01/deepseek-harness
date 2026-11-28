//! Native file-type classification and artwork for `FileTypeIcon.tsx`.
//!
//! The detailed square artwork is embedded in [`super::generated_code_artwork`].
//! Unlike the React implementation it does not need a per-instance id rewrite:
//! GPUI rasterizes every SVG document independently, so ids cannot collide in a
//! shared DOM. Keeping the bytes stable also lets GPUI's image cache share them.

use std::{collections::HashMap, sync::Arc};

use dsh_ui_prelude::{
    ActiveTheme,
    gpui::{self, App, Image, ImageFormat, Img, Rgba, prelude::*, px},
};

use super::generated_code_artwork::{CODE_FILE_ICON_ID_TOKEN, artwork_for};

/// A code or configuration file category with its own full-color square glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CodeFileType {
    Angular,
    C,
    Clojure,
    CMake,
    Cpp,
    CSharp,
    Css,
    Dart,
    Docker,
    Elixir,
    Env,
    Erlang,
    Flutter,
    Git,
    Go,
    Graphql,
    Haskell,
    Ini,
    Java,
    Javascript,
    Json,
    Kotlin,
    Lua,
    Makefile,
    Node,
    ObjectiveC,
    Perl,
    Php,
    Powershell,
    Protobuf,
    Python,
    R,
    React,
    Ruby,
    Rust,
    Scala,
    Shell,
    Solidity,
    Sql,
    Svelte,
    Swift,
    Toml,
    Typescript,
    Vue,
    Wasm,
    Xml,
    Yaml,
    Zig,
}

impl CodeFileType {
    pub const ALL: &'static [Self] = &[
        Self::Angular,
        Self::C,
        Self::Clojure,
        Self::CMake,
        Self::Cpp,
        Self::CSharp,
        Self::Css,
        Self::Dart,
        Self::Docker,
        Self::Elixir,
        Self::Env,
        Self::Erlang,
        Self::Flutter,
        Self::Git,
        Self::Go,
        Self::Graphql,
        Self::Haskell,
        Self::Ini,
        Self::Java,
        Self::Javascript,
        Self::Json,
        Self::Kotlin,
        Self::Lua,
        Self::Makefile,
        Self::Node,
        Self::ObjectiveC,
        Self::Perl,
        Self::Php,
        Self::Powershell,
        Self::Protobuf,
        Self::Python,
        Self::R,
        Self::React,
        Self::Ruby,
        Self::Rust,
        Self::Scala,
        Self::Shell,
        Self::Solidity,
        Self::Sql,
        Self::Svelte,
        Self::Swift,
        Self::Toml,
        Self::Typescript,
        Self::Vue,
        Self::Wasm,
        Self::Xml,
        Self::Yaml,
        Self::Zig,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Angular => "angular",
            Self::C => "c",
            Self::Clojure => "clojure",
            Self::CMake => "cmake",
            Self::Cpp => "cpp",
            Self::CSharp => "csharp",
            Self::Css => "css",
            Self::Dart => "dart",
            Self::Docker => "docker",
            Self::Elixir => "elixir",
            Self::Env => "env",
            Self::Erlang => "erlang",
            Self::Flutter => "flutter",
            Self::Git => "git",
            Self::Go => "go",
            Self::Graphql => "graphql",
            Self::Haskell => "haskell",
            Self::Ini => "ini",
            Self::Java => "java",
            Self::Javascript => "javascript",
            Self::Json => "json",
            Self::Kotlin => "kotlin",
            Self::Lua => "lua",
            Self::Makefile => "makefile",
            Self::Node => "node",
            Self::ObjectiveC => "objective-c",
            Self::Perl => "perl",
            Self::Php => "php",
            Self::Powershell => "powershell",
            Self::Protobuf => "protobuf",
            Self::Python => "python",
            Self::R => "r",
            Self::React => "react",
            Self::Ruby => "ruby",
            Self::Rust => "rust",
            Self::Scala => "scala",
            Self::Shell => "shell",
            Self::Solidity => "solidity",
            Self::Sql => "sql",
            Self::Svelte => "svelte",
            Self::Swift => "swift",
            Self::Toml => "toml",
            Self::Typescript => "typescript",
            Self::Vue => "vue",
            Self::Wasm => "wasm",
            Self::Xml => "xml",
            Self::Yaml => "yaml",
            Self::Zig => "zig",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|kind| kind.as_str() == value)
    }
}

/// Optional project files used by context-sensitive code-icon rules.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileTypeProjectContext {
    /// Text content keyed by project-relative or basename path.
    pub files: HashMap<String, String>,
}

impl FileTypeProjectContext {
    pub fn new(files: impl IntoIterator<Item = (String, String)>) -> Self {
        Self {
            files: files.into_iter().collect(),
        }
    }
}

/// Closed presentation category. Detailed variants are flattened in the TypeScript
/// union; Rust nests them so the exhaustive traditional match remains small.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileType {
    Detailed(CodeFileType),
    Code,
    Excel,
    Folder,
    Html,
    Image,
    Markdown,
    Other,
    Pdf,
    Ppt,
    Video,
    Word,
}

/// Compatibility name for consumers that pass an already resolved category.
pub type FileTypeKind = FileType;

impl FileType {
    pub fn is_detailed(self) -> bool {
        matches!(self, Self::Detailed(_))
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Detailed(kind) => kind.as_str(),
            Self::Code => "code",
            Self::Excel => "excel",
            Self::Folder => "folder",
            Self::Html => "html",
            Self::Image => "image",
            Self::Markdown => "markdown",
            Self::Other => "other",
            Self::Pdf => "pdf",
            Self::Ppt => "ppt",
            Self::Video => "video",
            Self::Word => "word",
        }
    }
}

fn basename(path: &str) -> &str {
    let slash = path.rfind('/');
    let backslash = path.rfind('\\');
    let index = match (slash, backslash) {
        (Some(a), Some(b)) => a.max(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return path,
    };
    &path[index + 1..]
}

/// Extract the final suffix from a file path without changing its case.
pub fn file_extension(path: &str) -> &str {
    let name = basename(path);
    name.rfind('.').map_or("", |dot| &name[dot + 1..])
}

fn exact_code_name_type(name: &str) -> Option<CodeFileType> {
    Some(match name {
        ".bash_profile" | ".bashrc" | ".profile" | ".zprofile" | ".zshrc" => CodeFileType::Shell,
        ".env" => CodeFileType::Env,
        ".gitattributes" | ".gitconfig" | ".gitignore" | ".gitmodules" | ".mailmap"
        | "commit_editmsg" => CodeFileType::Git,
        "bsdmakefile" | "gnumakefile" | "makefile" => CodeFileType::Makefile,
        "cmakelists.txt" => CodeFileType::CMake,
        "compose.yaml"
        | "compose.yml"
        | "docker-compose.yaml"
        | "docker-compose.yml"
        | "dockerfile" => CodeFileType::Docker,
        "gemfile" | "guardfile" | "podfile" | "rakefile" => CodeFileType::Ruby,
        "npm-shrinkwrap.json" | "package-lock.json" | "package.json" => CodeFileType::Node,
        _ => return None,
    })
}

fn prefixed_code_name_type(name: &str) -> Option<CodeFileType> {
    if name.starts_with("dockerfile.") {
        Some(CodeFileType::Docker)
    } else if name.starts_with(".env.") {
        Some(CodeFileType::Env)
    } else {
        None
    }
}

fn suffixed_code_name_type(name: &str) -> Option<CodeFileType> {
    for (suffix, kind) in [
        (".component.ts", CodeFileType::Angular),
        (".component.html", CodeFileType::Angular),
        (".directive.ts", CodeFileType::Angular),
        (".service.ts", CodeFileType::Angular),
        (".module.ts", CodeFileType::Angular),
        (".pipe.ts", CodeFileType::Angular),
        (".guard.ts", CodeFileType::Angular),
        (".interceptor.ts", CodeFileType::Angular),
        (".dockerfile", CodeFileType::Docker),
    ] {
        if name.ends_with(suffix) {
            return Some(kind);
        }
    }
    None
}

fn code_extension_type(extension: &str) -> Option<CodeFileType> {
    Some(match extension {
        "bash" | "csh" | "fish" | "ksh" | "sh" | "tcsh" | "zsh" => CodeFileType::Shell,
        "c" | "h" => CodeFileType::C,
        "c++" | "cc" | "cpp" | "cxx" | "h++" | "hh" | "hpp" | "hxx" | "ipp" | "tpp" => {
            CodeFileType::Cpp
        }
        "cfg" | "ini" => CodeFileType::Ini,
        "cjs" | "es6" | "js" | "mjs" => CodeFileType::Javascript,
        "clj" | "cljc" | "cljs" | "edn" => CodeFileType::Clojure,
        "cmake" => CodeFileType::CMake,
        "cs" | "csx" => CodeFileType::CSharp,
        "css" => CodeFileType::Css,
        "cts" | "mts" | "ts" => CodeFileType::Typescript,
        "dart" => CodeFileType::Dart,
        "dtd" | "plist" | "xml" | "xsd" | "xsl" | "xslt" => CodeFileType::Xml,
        "env" => CodeFileType::Env,
        "erl" | "escript" | "hrl" => CodeFileType::Erlang,
        "ex" | "exs" => CodeFileType::Elixir,
        "gemspec" | "rake" | "rb" => CodeFileType::Ruby,
        "go" => CodeFileType::Go,
        "gql" | "graphql" => CodeFileType::Graphql,
        "hs" | "lhs" => CodeFileType::Haskell,
        "java" => CodeFileType::Java,
        "json" | "json5" | "jsonc" => CodeFileType::Json,
        "jsx" | "tsx" => CodeFileType::React,
        "kt" | "kts" => CodeFileType::Kotlin,
        "lua" => CodeFileType::Lua,
        "m" | "mm" | "pch" => CodeFileType::ObjectiveC,
        "mak" | "mk" => CodeFileType::Makefile,
        "node" => CodeFileType::Node,
        "php" | "php3" | "php4" | "php5" | "phps" | "phtml" => CodeFileType::Php,
        "pl" | "pm" | "pod" | "t" => CodeFileType::Perl,
        "proto" => CodeFileType::Protobuf,
        "ps1" | "psd1" | "psm1" => CodeFileType::Powershell,
        "py" | "pyi" | "pyw" | "pyx" => CodeFileType::Python,
        "r" | "rmd" => CodeFileType::R,
        "rs" => CodeFileType::Rust,
        "sc" | "scala" => CodeFileType::Scala,
        "sol" => CodeFileType::Solidity,
        "sql" => CodeFileType::Sql,
        "svelte" => CodeFileType::Svelte,
        "swift" => CodeFileType::Swift,
        "toml" => CodeFileType::Toml,
        "vue" => CodeFileType::Vue,
        "wasm" | "wast" | "wat" => CodeFileType::Wasm,
        "yaml" | "yml" => CodeFileType::Yaml,
        "zig" => CodeFileType::Zig,
        _ => return None,
    })
}

/// Resolve the most specific code/configuration icon according to the source priority.
pub fn classify_code_file_type(
    name: &str,
    extension: &str,
    context: Option<&FileTypeProjectContext>,
) -> Option<CodeFileType> {
    if let exact @ Some(_) = exact_code_name_type(name) {
        return exact;
    }
    if let prefixed @ Some(_) = prefixed_code_name_type(name) {
        return prefixed;
    }
    if let suffixed @ Some(_) = suffixed_code_name_type(name) {
        return suffixed;
    }
    if extension == "dart"
        && let Some(context) = context
    {
        let pubspec = context
            .files
            .iter()
            .find(|(path, _)| basename(path).eq_ignore_ascii_case("pubspec.yaml"))
            .map(|(_, content)| content);
        if pubspec.is_some_and(|content| content.contains("flutter:")) {
            return Some(CodeFileType::Flutter);
        }
    }
    code_extension_type(extension)
}

fn traditional_extension_type(extension: &str) -> Option<FileType> {
    Some(match extension {
        "scss" | "sass" | "less" | "vue" | "svelte" | "astro" | "bat" | "cmd" => FileType::Code,
        "csv" | "tsv" | "xls" | "xlsx" | "xlsm" | "xlsb" | "xlt" | "xltx" | "xltm" | "ods"
        | "ots" | "fods" | "numbers" => FileType::Excel,
        "html" | "htm" => FileType::Html,
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "avif" | "bmp" | "ico" | "tif"
        | "tiff" | "heic" | "heif" => FileType::Image,
        "md" | "mdx" | "markdown" => FileType::Markdown,
        "pdf" => FileType::Pdf,
        "ppt" | "pptx" | "key" => FileType::Ppt,
        "mp4" | "mov" | "m4v" | "webm" | "mkv" | "avi" | "mpg" | "mpeg" => FileType::Video,
        "doc" | "docx" | "rtf" | "odt" | "pages" => FileType::Word,
        _ => return None,
    })
}

/// Classify a file path or name for file-card presentation.
pub fn classify_file_type(path: &str, context: Option<&FileTypeProjectContext>) -> FileType {
    let name = basename(path).to_lowercase();
    let extension = file_extension(&name).to_lowercase();
    if let Some(kind) = classify_code_file_type(&name, &extension, context) {
        return FileType::Detailed(kind);
    }
    match name.as_str() {
        "changelog" | "contributing" | "readme" => return FileType::Markdown,
        _ => {}
    }
    traditional_extension_type(&extension).unwrap_or(FileType::Other)
}

/// Test whether an extension belongs to the established coarse link-icon code category.
pub fn is_link_code_extension(extension: &str) -> bool {
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "ts" | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "cts"
            | "mts"
            | "css"
            | "scss"
            | "sass"
            | "less"
            | "html"
            | "htm"
            | "vue"
            | "svelte"
            | "astro"
            | "json"
            | "jsonc"
            | "json5"
            | "yaml"
            | "yml"
            | "toml"
            | "xml"
            | "ini"
            | "env"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "ps1"
            | "bat"
            | "cmd"
            | "py"
            | "pyi"
            | "rb"
            | "rs"
            | "go"
            | "java"
            | "kt"
            | "kts"
            | "c"
            | "cc"
            | "cpp"
            | "cxx"
            | "h"
            | "hh"
            | "hpp"
            | "cs"
            | "php"
            | "swift"
            | "sql"
            | "proto"
            | "graphql"
            | "gql"
            | "lua"
            | "r"
            | "pl"
            | "scala"
            | "clj"
            | "cljs"
            | "ex"
            | "exs"
            | "erl"
            | "hs"
            | "dart"
    )
}

fn css_color(color: Rgba) -> String {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (r, g, b) = (channel(color.r), channel(color.g), channel(color.b));
    if (color.a - 1.0).abs() < f32::EPSILON {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("rgba({r},{g},{b},{:.3})", color.a.clamp(0.0, 1.0))
    }
}

/// The violet in the supplied image/video artwork, intentionally not a design-platform token.
pub fn file_type_violet() -> Rgba {
    Rgba {
        r: 139.0 / 255.0,
        g: 118.0 / 255.0,
        b: 246.0 / 255.0,
        a: 1.0,
    }
}

/// Default category color from `FileTypeIcon.module.css`.
pub fn default_file_type_color(kind: FileType, cx: &App) -> Rgba {
    let p = cx.theme().palette;
    match kind {
        FileType::Detailed(_) => p.static_neutral_1000,
        FileType::Code | FileType::Html | FileType::Markdown => p.static_deepseek_500,
        FileType::Excel => p.static_green_500,
        FileType::Folder => p.static_amber_400,
        FileType::Image | FileType::Video => file_type_violet(),
        FileType::Other => p.static_neutral_bluish_300,
        FileType::Pdf => p.static_red_600,
        FileType::Ppt => p.static_amber_500,
        FileType::Word => p.static_deepseek_450,
    }
}

const FILE_BODY: &str = r#"M8.48924 28H19.5108C21.6479 28 22.7165 28 23.5594 27.6509C24.6833 27.1853 25.5762 26.2924 26.0417 25.1685C26.3909 24.3256 26.3909 23.257 26.3909 21.1199V8.79443C26.3909 8.32877 26.3909 8.09593 26.3471 7.87507C26.2887 7.58058 26.173 7.30042 26.0067 7.05048C25.882 6.86303 25.7177 6.69799 25.3893 6.36792L20.0611 1.01354C19.7304 0.681235 19.5651 0.515081 19.3769 0.38885C19.126 0.220541 18.8443 0.103463 18.5481 0.0443412C18.3259 0 18.0915 0 17.6226 0H8.48924C6.35209 0 5.28351 0 4.4406 0.349145C3.31672 0.814671 2.4238 1.70759 1.95828 2.83147C1.60913 3.67438 1.60913 4.74296 1.60913 6.88011V21.1199C1.60913 23.257 1.60913 24.3256 1.95828 25.1685C2.4238 26.2924 3.31672 27.1853 4.4406 27.6509C5.28351 28 6.35209 28 8.48924 28Z"#;
const FILE_FOLD: &str = r#"M26.3909 7.37445L19.0525 0V3.77445C19.0525 4.89271 19.0525 5.45184 19.2352 5.89289C19.4788 6.48096 19.946 6.94818 20.5341 7.19176C20.9751 7.37445 21.5342 7.37445 22.6525 7.37445H26.3909Z"#;
const FILE_MARK_TRANSFORM: &str = "translate(14 16) scale(1.12) translate(-14 -16)";
const LARGE_FILE_MARK_TRANSFORM: &str = "translate(14 16) scale(1.22) translate(-14 -16)";
const FOLDER_MARK_TRANSFORM: &str = "translate(14 13.0693) scale(1.12) translate(-14 -13.0693)";

fn file_wrap(mark: &str, color: Rgba, muted: bool, transform: Option<&str>) -> String {
    let body = css_color(color);
    let fold = if muted {
        css_color(Rgba {
            r: 0.635294,
            g: 0.643137,
            b: 0.650980,
            a: 1.0,
        })
    } else {
        "rgba(255,255,255,0.7)".to_string()
    };
    let transform = transform.map_or(String::new(), |value| format!(" transform=\"{value}\""));
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 28 28\" fill=\"none\"><path d=\"{FILE_BODY}\" fill=\"{body}\"/><path d=\"{FILE_FOLD}\" fill=\"{fold}\"/>{}</svg>",
        if mark.is_empty() {
            String::new()
        } else {
            format!("<g color=\"white\" data-file-type-mark{transform}>{mark}</g>")
        }
    )
}

fn traditional_svg(kind: FileType, color: Rgba) -> String {
    match kind {
        FileType::Folder => {
            let body = css_color(color);
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 28 28\" fill=\"none\"><path d=\"M2.80078 10.2112C2.80078 9.52802 2.80078 9.18642 2.85314 8.866C2.98648 8.05 3.36942 7.29538 3.94925 6.70595C4.17694 6.4745 4.45264 6.2728 5.00404 5.86939C5.29197 5.65874 5.43594 5.55342 5.58711 5.46632C5.97089 5.24521 6.39638 5.10618 6.83667 5.05803C7.01011 5.03906 7.18849 5.03906 7.54524 5.03906H11.6543C12.4669 5.03906 12.8732 5.03906 13.2599 5.13697C13.3882 5.16945 13.5143 5.20986 13.6375 5.25795C14.0091 5.40294 14.3398 5.63902 15.0012 6.1112L16.2632 7.01224C16.5526 7.21881 16.6972 7.3221 16.8598 7.38553C16.9137 7.40657 16.9689 7.42425 17.025 7.43846C17.1942 7.4813 17.372 7.4813 17.7275 7.4813H19.8008C22.0506 7.4813 23.1755 7.4813 23.9641 8.05425C24.2188 8.23928 24.4428 8.46326 24.6278 8.71794C25.2008 9.50654 25.2008 10.6315 25.2008 12.8813V18.7283C25.2008 20.9781 25.2008 22.1031 24.6278 22.8917C24.4428 23.1463 24.2188 23.3703 23.9641 23.5554C23.1755 24.1283 22.0506 24.1283 19.8008 24.1283H8.20077C5.95094 24.1283 4.82602 24.1283 4.03743 23.5554C3.78274 23.3703 3.55877 23.1463 3.37373 22.8917C2.80078 22.1031 2.80078 20.9781 2.80078 18.7283V10.2112Z\" fill=\"{body}\"/><g color=\"white\" data-file-type-mark transform=\"{FOLDER_MARK_TRANSFORM}\"><path d=\"M6.31445 13.0693H21.6893\" stroke=\"white\" stroke-width=\"2.38\"/></g></svg>"
            )
        }
        FileType::Code => file_wrap(
            r#"<path d="M10.0053 13.126L7.0236 16.3788C6.96052 16.4476 6.96052 16.5532 7.0236 16.622L10.0053 19.8748" stroke="white" stroke-width="1.35"/><path d="M17.9941 13.126L20.9759 16.3788C21.039 16.4476 21.039 16.5532 20.9759 16.622L17.9941 19.8748" stroke="white" stroke-width="1.35"/><path d="M15.2652 12.957L12.7344 20.0433" stroke="white" stroke-width="1.35"/>"#,
            color,
            false,
            None,
        ),
        FileType::Excel => file_wrap(
            r#"<path d="M14 11.5H11.4C10.5599 11.5 10.1399 11.5 9.81901 11.6635C9.53677 11.8073 9.3073 12.0368 9.16349 12.319C9 12.6399 9 13.0599 9 13.9V16.5M14 11.5H16.6C17.4401 11.5 17.8601 11.5 18.181 11.6635C18.4632 11.8073 18.6927 12.0368 18.8365 12.319C19 12.6399 19 13.0599 19 13.9V16.5M14 11.5V21.5M14 21.5H16.6C17.4401 21.5 17.8601 21.5 18.181 21.3365C18.4632 21.1927 18.6927 20.9632 18.8365 20.681C19 20.3601 19 19.9401 19 19.1V16.5M14 21.5H11.4C10.5599 21.5 10.1399 21.5 9.81901 21.3365C9.53677 21.1927 9.3073 20.9632 9.16349 20.681C9 20.3601 9 19.9401 9 19.1V16.5M19 16.5H9" stroke="white" stroke-width="1.2" fill="none"/>"#,
            color,
            false,
            None,
        ),
        FileType::Html => file_wrap(
            r#"<path fill-rule="evenodd" clip-rule="evenodd" d="M13.9994 9.68298C17.212 9.68298 19.8167 12.2872 19.8168 15.4997C19.8168 18.7123 17.2121 21.3171 13.9994 21.3171C10.7869 21.3169 8.18274 18.7122 8.18274 15.4997C8.1829 12.2873 10.787 9.68315 13.9994 9.68298ZM9.26213 16.0247C9.47025 17.9241 10.7936 19.4876 12.5639 20.0463C12.42 19.7977 12.2952 19.5152 12.1879 19.2116C11.885 18.3541 11.693 17.2434 11.6424 16.0247H9.26213ZM16.3565 16.0247C16.3059 17.2434 16.1145 18.3542 15.8116 19.2116C15.7044 19.5151 15.5788 19.7971 15.435 20.0456C17.2054 19.487 18.5293 17.9242 18.7374 16.0247H16.3565ZM12.6938 16.0247C12.7439 17.1459 12.9212 18.1334 13.1784 18.8616C13.332 19.2962 13.503 19.61 13.6686 19.805C13.834 19.9996 13.9473 20.0256 13.9994 20.0258C14.0514 20.0258 14.1651 20.0002 14.331 19.805C14.4966 19.61 14.6676 19.2962 14.8211 18.8616C15.0784 18.1334 15.2557 17.1459 15.3058 16.0247H12.6938ZM13.9994 10.733C13.9473 10.7331 13.834 10.7598 13.6686 10.9545C13.503 11.1494 13.3319 11.4633 13.1784 11.8978C12.903 12.6777 12.7188 13.7545 12.6849 14.9747H15.3147C15.2808 13.7545 15.0966 12.6777 14.8211 11.8978C14.6676 11.4633 14.4965 11.1494 14.331 10.9545C14.1651 10.7593 14.0514 10.733 13.9994 10.733ZM15.5888 11.0051C15.6701 11.1756 15.7444 11.3576 15.8116 11.5478C16.1343 12.4613 16.3308 13.6619 16.3647 14.9747H18.7374C18.5352 13.1307 17.2817 11.6036 15.5888 11.0051ZM12.4101 11.0051C10.7174 11.6037 9.46428 13.1308 9.26213 14.9747H11.6349C11.6688 13.6619 11.8652 12.4613 12.1879 11.5478C12.2551 11.3577 12.3288 11.1756 12.4101 11.0051Z" fill="white"/>"#,
            color,
            false,
            Some(FILE_MARK_TRANSFORM),
        ),
        FileType::Image => file_wrap(
            r#"<path d="M10.4212 15.9204C10.5756 15.6558 10.9579 15.6558 11.1123 15.9204L13.6493 20.2696C13.8048 20.5362 13.6125 20.8711 13.3037 20.8711H8.22974C7.92102 20.8711 7.72868 20.5362 7.88423 20.2696L10.4212 15.9204Z" fill="white"/><path d="M15.4981 13.186C15.6505 12.9117 16.0451 12.9117 16.1975 13.186L20.1368 20.2769C20.2849 20.5435 20.0922 20.8711 19.7872 20.8711H11.9084C11.6034 20.8711 11.4107 20.5435 11.5588 20.2769L15.4981 13.186Z" fill="white"/><path d="M11.8603 11.3997C11.8603 12.286 11.1418 13.0045 10.2555 13.0045C9.36924 13.0045 8.65076 12.286 8.65076 11.3997C8.65076 10.5134 9.36924 9.79492 10.2555 9.79492C11.1418 9.79492 11.8603 10.5134 11.8603 11.3997Z" fill="white"/>"#,
            color,
            false,
            Some(FILE_MARK_TRANSFORM),
        ),
        FileType::Markdown => file_wrap(
            r#"<path d="M8.7588 19.5V14.6H9.8998L11.9298 17.932H11.3278L13.3018 14.6H14.4428L14.4568 19.5H13.1828L13.1688 16.539H13.3858L11.9088 19.017H11.2928L9.7738 16.539H10.0398V19.5H8.7588ZM15.4375 19.5V14.6H17.7545C18.2958 14.6 18.7718 14.7003 19.1825 14.901C19.5932 15.1017 19.9128 15.384 20.1415 15.748C20.3748 16.112 20.4915 16.546 20.4915 17.05C20.4915 17.5493 20.3748 17.9833 20.1415 18.352C19.9128 18.716 19.5932 18.9983 19.1825 19.199C18.7718 19.3997 18.2958 19.5 17.7545 19.5H15.4375ZM16.8235 18.394H17.6985C17.9785 18.394 18.2212 18.3427 18.4265 18.24C18.6365 18.1327 18.7998 17.9787 18.9165 17.778C19.0332 17.5727 19.0915 17.33 19.0915 17.05C19.0915 16.7653 19.0332 16.5227 18.9165 16.322C18.7998 16.1213 18.6365 15.9697 18.4265 15.867C18.2212 15.7597 17.9785 15.706 17.6985 15.706H16.8235V18.394Z" fill="white"/>"#,
            color,
            false,
            Some(LARGE_FILE_MARK_TRANSFORM),
        ),
        FileType::Other => file_wrap("", color, true, None),
        FileType::Pdf => file_wrap(
            r#"<path d="M6.80616 19.5V14.6H9.04616C9.49416 14.6 9.87916 14.6723 10.2012 14.817C10.5278 14.9617 10.7798 15.1717 10.9572 15.447C11.1345 15.7177 11.2232 16.0397 11.2232 16.413C11.2232 16.7817 11.1345 17.1013 10.9572 17.372C10.7798 17.6427 10.5278 17.8527 10.2012 18.002C9.87916 18.1467 9.49416 18.219 9.04616 18.219H7.57616L8.19216 17.617V19.5H6.80616ZM8.19216 17.764L7.57616 17.127H8.96216C9.2515 17.127 9.46616 17.064 9.60616 16.938C9.75083 16.812 9.82316 16.637 9.82316 16.413C9.82316 16.1843 9.75083 16.007 9.60616 15.881C9.46616 15.755 9.2515 15.692 8.96216 15.692H7.57616L8.19216 15.055V17.764ZM11.8989 19.5V14.6H14.2159C14.7573 14.6 15.2333 14.7003 15.6439 14.901C16.0546 15.1017 16.3743 15.384 16.6029 15.748C16.8363 16.112 16.9529 16.546 16.9529 17.05C16.9529 17.5493 16.8363 17.9833 16.6029 18.352C16.3743 18.716 16.0546 18.9983 15.6439 19.199C15.2333 19.3997 14.7573 19.5 14.2159 19.5H11.8989ZM13.2849 18.394H14.1599C14.4399 18.394 14.6826 18.3427 14.8879 18.24C15.0979 18.1327 15.2613 17.9787 15.3779 17.778C15.4946 17.5727 15.5529 17.33 15.5529 17.05C15.5529 16.7653 15.4946 16.5227 15.3779 16.322C15.2613 16.1213 15.0979 15.9697 14.8879 15.867C14.6826 15.7597 14.4399 15.706 14.1599 15.706H13.2849V18.394ZM17.6821 19.5V14.6H21.5251V15.671H19.0681V19.5H17.6821ZM18.9701 17.82V16.749H21.2311V17.82H18.9701Z" fill="white"/>"#,
            color,
            false,
            Some(LARGE_FILE_MARK_TRANSFORM),
        ),
        FileType::Ppt => file_wrap(
            r#"<path d="M11.0132 20.5V13.5H14.2132C14.8532 13.5 15.4032 13.6033 15.8632 13.81C16.3299 14.0167 16.6899 14.3167 16.9432 14.71C17.1966 15.0967 17.3232 15.5567 17.3232 16.09C17.3232 16.6167 17.1966 17.0733 16.9432 17.46C16.6899 17.8467 16.3299 18.1467 15.8632 18.36C15.4032 18.5667 14.8532 18.67 14.2132 18.67H12.1132L12.9932 17.81V20.5H11.0132ZM12.9932 18.02L12.1132 17.11H14.0932C14.5066 17.11 14.8132 17.02 15.0132 16.84C15.2199 16.66 15.3232 16.41 15.3232 16.09C15.3232 15.7633 15.2199 15.51 15.0132 15.33C14.8132 15.15 14.5066 15.06 14.0932 15.06H12.1132L12.9932 14.15V18.02Z" fill="white"/>"#,
            color,
            false,
            Some(LARGE_FILE_MARK_TRANSFORM),
        ),
        FileType::Video => file_wrap(
            r#"<path d="M17.5 14.634C18.1667 15.0189 18.1667 15.9811 17.5 16.366L11.5 19.8301C10.8333 20.215 10 19.7339 10 18.9641L10 12.0359C10 11.2661 10.8333 10.785 11.5 11.1699L17.5 14.634Z" fill="white"/>"#,
            color,
            false,
            Some(FILE_MARK_TRANSFORM),
        ),
        FileType::Word => file_wrap(
            r#"<path d="M10.5118 20.5L8.24179 13.5H10.2818L12.1918 19.56H11.1618L13.1718 13.5H14.9918L16.8918 19.56H15.9018L17.8718 13.5H19.7618L17.4918 20.5H15.3718L13.7518 15.35H14.3218L12.6318 20.5H10.5118Z" fill="white"/>"#,
            color,
            false,
            Some(LARGE_FILE_MARK_TRANSFORM),
        ),
        FileType::Detailed(_) => unreachable!("detailed code files use embedded artwork"),
    }
}

/// Serialize the exact native SVG document for a resolved category.
pub fn file_type_svg(kind: FileType, color: Rgba) -> String {
    if let FileType::Detailed(code) = kind {
        let inner = artwork_for(code.as_str())
            .unwrap_or_else(|| panic!("missing generated artwork for {}", code.as_str()))
            .replace(CODE_FILE_ICON_ID_TOKEN, "native");
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 20 20\">{inner}</svg>")
    } else {
        traditional_svg(kind, color)
    }
}

/// Create the native image element for a resolved category.
pub fn file_type_image(kind: FileType, size: f32, color: Rgba) -> Img {
    let svg = file_type_svg(kind, color);
    let image = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
    gpui::img(image).size(px(size))
}

/// Specification equivalent to `FileTypeIconProps`: either a path to classify or a kind.
#[derive(Clone, Debug)]
pub enum FileTypeIconSpec {
    Path {
        path: String,
        context: Option<FileTypeProjectContext>,
    },
    Kind(FileTypeKind),
}

/// Value-oriented native replacement for the React `FileTypeIcon` component.
#[derive(Clone, Debug)]
pub struct FileTypeIcon {
    pub spec: FileTypeIconSpec,
    pub size: f32,
    /// `--dsh-file-type-icon-color`; `None` uses the category default.
    pub color_override: Option<Rgba>,
}

impl FileTypeIcon {
    pub fn path(path: impl Into<String>) -> Self {
        Self {
            spec: FileTypeIconSpec::Path {
                path: path.into(),
                context: None,
            },
            size: 28.0,
            color_override: None,
        }
    }

    pub fn kind(kind: FileTypeKind) -> Self {
        Self {
            spec: FileTypeIconSpec::Kind(kind),
            size: 28.0,
            color_override: None,
        }
    }

    pub fn context(mut self, context: FileTypeProjectContext) -> Self {
        if let FileTypeIconSpec::Path { context: slot, .. } = &mut self.spec {
            *slot = Some(context);
        }
        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn color(mut self, color: Rgba) -> Self {
        self.color_override = Some(color);
        self
    }

    pub fn resolved_type(&self) -> FileType {
        match &self.spec {
            FileTypeIconSpec::Path { path, context } => classify_file_type(path, context.as_ref()),
            FileTypeIconSpec::Kind(kind) => *kind,
        }
    }

    pub fn render(&self, cx: &App) -> Img {
        let kind = self.resolved_type();
        let color = self
            .color_override
            .unwrap_or_else(|| default_file_type_color(kind, cx));
        file_type_image(kind, self.size, color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classify(path: &str) -> FileType {
        classify_file_type(path, None)
    }

    #[test]
    fn extension_and_basename_match_web_rules() {
        assert_eq!(file_extension("a/b\\C.JSON"), "JSON");
        assert_eq!(file_extension("no-extension"), "");
        assert_eq!(file_extension(".env"), "env");
        assert_eq!(
            classify("src/lib.rs"),
            FileType::Detailed(CodeFileType::Rust)
        );
        assert_eq!(
            classify("dir/package.json"),
            FileType::Detailed(CodeFileType::Node)
        );
        assert_eq!(
            classify("Dockerfile.web"),
            FileType::Detailed(CodeFileType::Docker)
        );
        assert_eq!(
            classify("app.component.ts"),
            FileType::Detailed(CodeFileType::Angular)
        );
        assert_eq!(classify("README"), FileType::Markdown);
        assert_eq!(classify("image.HEIC"), FileType::Image);
        assert_eq!(classify("constructor"), FileType::Other);
        assert_eq!(classify("__proto__.xls"), FileType::Excel);
    }

    #[test]
    fn detailed_classifier_precedes_traditional_extensions() {
        assert_eq!(
            classify("widget.vue"),
            FileType::Detailed(CodeFileType::Vue)
        );
        assert_eq!(
            classify("widget.svelte"),
            FileType::Detailed(CodeFileType::Svelte)
        );
        assert_eq!(classify("widget.astro"), FileType::Code);
        assert_eq!(
            classify("data.yaml"),
            FileType::Detailed(CodeFileType::Yaml)
        );
    }

    #[test]
    fn dart_flutter_requires_pubspec_flutter_key() {
        let plain = FileTypeProjectContext::new([("pubspec.yaml".into(), "name: x".into())]);
        let flutter = FileTypeProjectContext::new([(
            "packages/app/pubspec.yaml".into(),
            "dependencies:\n  flutter:\n".into(),
        )]);
        assert_eq!(
            classify_file_type("main.dart", Some(&plain)),
            FileType::Detailed(CodeFileType::Dart)
        );
        assert_eq!(
            classify_file_type("main.dart", Some(&flutter)),
            FileType::Detailed(CodeFileType::Flutter)
        );
    }

    #[test]
    fn every_detailed_kind_has_artwork() {
        for kind in CodeFileType::ALL {
            assert!(artwork_for(kind.as_str()).is_some(), "{kind:?}");
            let svg = file_type_svg(FileType::Detailed(*kind), file_type_violet());
            assert!(svg.starts_with("<svg"));
            assert!(svg.ends_with("</svg>"));
        }
        assert_eq!(CodeFileType::ALL.len(), 48);
    }

    #[test]
    fn traditional_svg_uses_original_viewbox_and_marks() {
        for kind in [
            FileType::Code,
            FileType::Excel,
            FileType::Folder,
            FileType::Html,
            FileType::Image,
            FileType::Markdown,
            FileType::Other,
            FileType::Pdf,
            FileType::Ppt,
            FileType::Video,
            FileType::Word,
        ] {
            let svg = file_type_svg(kind, file_type_violet());
            assert!(svg.contains("viewBox=\"0 0 28 28\""), "{kind:?}");
        }
    }
}
