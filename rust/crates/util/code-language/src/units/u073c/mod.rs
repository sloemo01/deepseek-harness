//! File-extension to syntax-highlighting language table shared by code
//! surfaces. Language ids are grammar ids; unrecognized suffixes render as
//! plain text.

/// Every recognized filename suffix, one entry each, in the oracle table's
/// insertion order.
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

fn language_for_extension(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "ts" | "tsx" | "mts" | "cts" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "sh" | "bash" | "zsh" => "shellscript",
        "fish" => "fish",
        "json" | "jsonc" | "jsonl" | "ndjson" | "ipynb" => "json",
        "csv" => "csv",
        "py" | "pyw" | "pyi" => "python",
        "rb" | "rake" | "gemspec" => "ruby",
        "go" => "go",
        "rs" => "rust",
        "java" => "java",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => "cpp",
        "cs" => "csharp",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "php" => "php",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "ini" | "conf" | "cfg" | "properties" => "ini",
        "env" => "dotenv",
        "log" => "log",
        "diff" | "patch" => "diff",
        "http" => "http",
        "md" | "markdown" => "markdown",
        "mdx" => "mdx",
        "rst" => "rst",
        "tex" | "sty" | "cls" => "latex",
        "bib" => "bibtex",
        "adoc" => "asciidoc",
        "html" | "htm" | "xhtml" => "html",
        "css" => "css",
        "scss" => "scss",
        "less" => "less",
        "sql" => "sql",
        "xml" | "xsd" | "xsl" | "xslt" | "plist" | "svg" => "xml",
        "lua" => "lua",
        "bat" | "cmd" => "bat",
        "ps1" | "psm1" | "psd1" => "powershell",
        "r" => "r",
        "jl" => "julia",
        "dart" => "dart",
        "scala" => "scala",
        "clj" | "cljs" | "edn" => "clojure",
        "erl" | "hrl" => "erlang",
        "ex" | "exs" => "elixir",
        "hs" => "haskell",
        "fs" | "fsi" | "fsx" => "fsharp",
        "vb" => "vb",
        "pl" | "pm" => "perl",
        "v" => "verilog",
        "sv" | "svh" => "system-verilog",
        "graphql" | "gql" => "graphql",
        "proto" => "proto",
        "tf" | "tfvars" | "hcl" => "hcl",
        "nix" => "nix",
        "vue" => "vue",
        "svelte" => "svelte",
        "makefile" | "mk" => "make",
        "cmake" => "cmake",
        "gradle" | "groovy" => "groovy",
        _ => return None,
    })
}

fn short_for_language(language: &str) -> Option<&'static str> {
    Some(match language {
        "typescript" => "ts",
        "javascript" => "js",
        "shellscript" => "sh",
        "fish" => "fish",
        "json" => "json",
        "csv" => "csv",
        "python" => "py",
        "ruby" => "rb",
        "go" => "go",
        "rust" => "rs",
        "java" => "java",
        "c" => "c",
        "cpp" => "cpp",
        "csharp" => "cs",
        "kotlin" => "kotlin",
        "swift" => "swift",
        "php" => "php",
        "yaml" => "yaml",
        "toml" => "toml",
        "ini" => "ini",
        "dotenv" => "env",
        "log" => "log",
        "diff" => "diff",
        "http" => "http",
        "markdown" => "md",
        "mdx" => "mdx",
        "rst" => "rst",
        "latex" => "tex",
        "bibtex" => "bib",
        "asciidoc" => "adoc",
        "html" => "html",
        "css" => "css",
        "scss" => "scss",
        "less" => "less",
        "sql" => "sql",
        "xml" => "xml",
        "lua" => "lua",
        "bat" => "bat",
        "powershell" => "ps1",
        "r" => "r",
        "julia" => "jl",
        "dart" => "dart",
        "scala" => "scala",
        "clojure" => "clj",
        "erlang" => "erl",
        "elixir" => "ex",
        "haskell" => "hs",
        "fsharp" => "fs",
        "vb" => "vb",
        "perl" => "pl",
        "verilog" => "v",
        "system-verilog" => "sv",
        "graphql" => "graphql",
        "proto" => "proto",
        "hcl" => "hcl",
        "nix" => "nix",
        "vue" => "vue",
        "svelte" => "svelte",
        "make" => "make",
        "cmake" => "cmake",
        "groovy" => "groovy",
        _ => return None,
    })
}

fn extension_for_path(path: &str) -> Option<String> {
    let slash = path.rfind(['/', '\\']).map_or(0, |index| index + 1);
    let base = &path[slash..];
    let dot = base.rfind('.')?;
    Some(base[dot + 1..].to_ascii_lowercase())
}

/// Derive the syntax-highlighting language from a filename or path,
/// case-insensitively. Both `/` and `\` are path separators.
pub fn language_for_path(path: &str) -> Option<&'static str> {
    extension_for_path(path).and_then(|extension| language_for_extension(&extension))
}

/// Derive the Host read card's persisted short `lang` hint from a path.
pub fn read_lang_hint_for_path(path: &str) -> Option<&'static str> {
    let extension = extension_for_path(path)?;
    let canonical = language_for_extension(&extension)?;
    Some(match extension.as_str() {
        "tsx" => "tsx",
        "jsx" => "jsx",
        "tf" => "tf",
        "tfvars" => "tfvars",
        "gradle" => "gradle",
        _ => short_for_language(canonical)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_paths_like_the_oracle() {
        assert_eq!(language_for_path("src/main.TSX"), Some("typescript"));
        assert_eq!(language_for_path("C:\\dir\\main.PS1"), Some("powershell"));
        assert_eq!(language_for_path(".env"), Some("dotenv"));
        assert_eq!(language_for_path(".gitignore"), None);
        assert_eq!(language_for_path("Makefile"), None);
    }

    #[test]
    fn read_hints_are_short_stable_labels() {
        assert_eq!(read_lang_hint_for_path("a.tsx"), Some("tsx"));
        assert_eq!(read_lang_hint_for_path("a.tf"), Some("tf"));
        assert_eq!(read_lang_hint_for_path("a.hcl"), Some("hcl"));
        assert_eq!(read_lang_hint_for_path("a.ps1"), Some("ps1"));
        assert_eq!(read_lang_hint_for_path("a.unknown"), None);
    }

    #[test]
    fn extension_inventory_is_unique_and_complete() {
        let mut sorted = CODE_HIGHLIGHT_EXTENSIONS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), CODE_HIGHLIGHT_EXTENSIONS.len());
        assert!(
            CODE_HIGHLIGHT_EXTENSIONS
                .iter()
                .all(|extension| language_for_extension(extension).is_some())
        );
    }
}
