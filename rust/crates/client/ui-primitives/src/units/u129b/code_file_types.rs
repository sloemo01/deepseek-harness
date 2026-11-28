//! Code and configuration file-type classification for detailed file glyphs.

use dsh_prelude::serde::{Deserialize, Serialize};

/// A code or configuration file category with its own full-color square glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CodeFileType {
    Angular,
    C,
    Clojure,
    Cmake,
    Cpp,
    Csharp,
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
    #[serde(rename = "objective-c")]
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
        Self::Cmake,
        Self::Cpp,
        Self::Csharp,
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

    /// The source spelling used in icon manifests, CSS/data hooks, and serialized metadata.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Angular => "angular",
            Self::C => "c",
            Self::Clojure => "clojure",
            Self::Cmake => "cmake",
            Self::Cpp => "cpp",
            Self::Csharp => "csharp",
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
}

/// Optional project files used by context-sensitive code-icon rules. Entries
/// preserve insertion order because the TypeScript record enumeration is ordered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileTypeProjectContext {
    pub files: Vec<(String, String)>,
}

impl FileTypeProjectContext {
    pub fn new(files: Vec<(String, String)>) -> Self {
        Self { files }
    }
}

fn file_name_type(name: &str) -> Option<CodeFileType> {
    Some(match name {
        ".bash_profile" | ".bashrc" | ".profile" | ".zprofile" | ".zshrc" => CodeFileType::Shell,
        ".env" => CodeFileType::Env,
        ".gitattributes" | ".gitconfig" | ".gitignore" | ".gitmodules" | ".mailmap"
        | "commit_editmsg" => CodeFileType::Git,
        "bsdmakefile" | "gnumakefile" | "makefile" => CodeFileType::Makefile,
        "cmakelists.txt" => CodeFileType::Cmake,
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

fn file_name_suffix_type(name: &str) -> Option<CodeFileType> {
    for (suffix, file_type) in [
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
            return Some(file_type);
        }
    }
    None
}

fn extension_type(extension: &str) -> Option<CodeFileType> {
    Some(match extension {
        "bash" | "csh" | "fish" | "ksh" | "sh" | "tcsh" | "zsh" => CodeFileType::Shell,
        "c" | "h" => CodeFileType::C,
        "c++" | "cc" | "cpp" | "cxx" | "h++" | "hh" | "hpp" | "hxx" | "ipp" | "tpp" => {
            CodeFileType::Cpp
        }
        "cfg" | "ini" => CodeFileType::Ini,
        "cjs" | "es6" | "js" | "mjs" => CodeFileType::Javascript,
        "clj" | "cljc" | "cljs" | "edn" => CodeFileType::Clojure,
        "cmake" => CodeFileType::Cmake,
        "cs" | "csx" => CodeFileType::Csharp,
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

fn basename(path: &str) -> &str {
    let slash = path.rfind('/').map_or(0, |index| index + 1);
    let backslash = path.rfind('\\').map_or(0, |index| index + 1);
    &path[slash.max(backslash)..]
}

/// Test whether a resolved file type uses the full-color code-icon set.
pub fn is_code_file_type(file_type: &str) -> bool {
    CodeFileType::ALL
        .iter()
        .any(|candidate| candidate.as_str() == file_type)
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

/// Resolve the most specific code/configuration icon according to the source map priority.
pub fn classify_code_file_type(
    name: &str,
    extension: &str,
    context: Option<&FileTypeProjectContext>,
) -> Option<CodeFileType> {
    if let Some(exact) = file_name_type(name) {
        return Some(exact);
    }
    if name.starts_with("dockerfile.") {
        return Some(CodeFileType::Docker);
    }
    if name.starts_with(".env.") {
        return Some(CodeFileType::Env);
    }
    if let Some(suffix) = file_name_suffix_type(name) {
        return Some(suffix);
    }
    if extension == "dart" {
        if let Some(context) = context {
            let pubspec = context
                .files
                .iter()
                .find(|(path, _)| basename(path).eq_ignore_ascii_case("pubspec.yaml"))
                .map(|(_, content)| content);
            if pubspec.is_some_and(|content| content.contains("flutter:")) {
                return Some(CodeFileType::Flutter);
            }
        }
    }
    extension_type(extension)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_prefix_suffix_and_extension_priority_match_source() {
        assert_eq!(
            classify_code_file_type("package.json", "json", None),
            Some(CodeFileType::Node)
        );
        assert_eq!(
            classify_code_file_type("dockerfile.web", "", None),
            Some(CodeFileType::Docker)
        );
        assert_eq!(
            classify_code_file_type(".env.local", "", None),
            Some(CodeFileType::Env)
        );
        assert_eq!(
            classify_code_file_type("app.component.ts", "ts", None),
            Some(CodeFileType::Angular)
        );
        assert_eq!(
            classify_code_file_type("main.rs", "rs", None),
            Some(CodeFileType::Rust)
        );
        assert_eq!(classify_code_file_type("README", "", None), None);
    }

    #[test]
    fn flutter_requires_pubspec_context() {
        let plain = FileTypeProjectContext::new(vec![("pubspec.yaml".into(), "name: x".into())]);
        let flutter = FileTypeProjectContext::new(vec![(
            "nested/pubspec.yaml".into(),
            "dependencies:\n  flutter:".into(),
        )]);
        assert_eq!(
            classify_code_file_type("main.dart", "dart", Some(&plain)),
            Some(CodeFileType::Dart)
        );
        assert_eq!(
            classify_code_file_type("main.dart", "dart", Some(&flutter)),
            Some(CodeFileType::Flutter)
        );
    }

    #[test]
    fn guards_use_source_spellings() {
        assert!(is_code_file_type("objective-c"));
        assert!(!is_code_file_type("constructor"));
        assert!(is_link_code_extension("TSX"));
        assert!(!is_link_code_extension("png"));
    }
}
