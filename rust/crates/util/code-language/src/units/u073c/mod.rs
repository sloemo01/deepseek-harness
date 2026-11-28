//! File-extension to syntax-highlighting language table shared by code
//! surfaces and the Host read tool's persisted `lang` hint.

/// Recognized extensions per canonical language id, in the TypeScript table's
/// declaration order. Values are lowercase extensions without the dot.
pub const LANGUAGE_EXTENSIONS: &[(&str, &[&str])] = &[
    ("typescript", &["ts", "tsx", "mts", "cts"]),
    ("javascript", &["js", "jsx", "mjs", "cjs"]),
    ("shellscript", &["sh", "bash", "zsh"]),
    ("fish", &["fish"]),
    ("json", &["json", "jsonc", "jsonl", "ndjson", "ipynb"]),
    ("csv", &["csv"]),
    ("python", &["py", "pyw", "pyi"]),
    ("ruby", &["rb", "rake", "gemspec"]),
    ("go", &["go"]),
    ("rust", &["rs"]),
    ("java", &["java"]),
    ("c", &["c", "h"]),
    ("cpp", &["cc", "cpp", "cxx", "hh", "hpp", "hxx"]),
    ("csharp", &["cs"]),
    ("kotlin", &["kt", "kts"]),
    ("swift", &["swift"]),
    ("php", &["php"]),
    ("yaml", &["yaml", "yml"]),
    ("toml", &["toml"]),
    ("ini", &["ini", "conf", "cfg", "properties"]),
    ("dotenv", &["env"]),
    ("log", &["log"]),
    ("diff", &["diff", "patch"]),
    ("http", &["http"]),
    ("markdown", &["md", "markdown"]),
    ("mdx", &["mdx"]),
    ("rst", &["rst"]),
    ("latex", &["tex", "sty", "cls"]),
    ("bibtex", &["bib"]),
    ("asciidoc", &["adoc"]),
    ("html", &["html", "htm", "xhtml"]),
    ("css", &["css"]),
    ("scss", &["scss"]),
    ("less", &["less"]),
    ("sql", &["sql"]),
    ("xml", &["xml", "xsd", "xsl", "xslt", "plist", "svg"]),
    ("lua", &["lua"]),
    ("bat", &["bat", "cmd"]),
    ("powershell", &["ps1", "psm1", "psd1"]),
    ("r", &["r"]),
    ("julia", &["jl"]),
    ("dart", &["dart"]),
    ("scala", &["scala"]),
    ("clojure", &["clj", "cljs", "edn"]),
    ("erlang", &["erl", "hrl"]),
    ("elixir", &["ex", "exs"]),
    ("haskell", &["hs"]),
    ("fsharp", &["fs", "fsi", "fsx"]),
    ("vb", &["vb"]),
    ("perl", &["pl", "pm"]),
    ("verilog", &["v"]),
    ("system-verilog", &["sv", "svh"]),
    ("graphql", &["graphql", "gql"]),
    ("proto", &["proto"]),
    ("hcl", &["tf", "tfvars", "hcl"]),
    ("nix", &["nix"]),
    ("vue", &["vue"]),
    ("svelte", &["svelte"]),
    ("make", &["makefile", "mk"]),
    ("cmake", &["cmake"]),
    ("groovy", &["gradle", "groovy"]),
];

/// Every recognized filename suffix, one entry each.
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

/// Persisted `lang` values a language-level short id cannot express.
fn read_lang_override(extension: &str) -> Option<&'static str> {
    match extension {
        "tsx" => Some("tsx"),
        "jsx" => Some("jsx"),
        "tf" => Some("tf"),
        "tfvars" => Some("tfvars"),
        "gradle" => Some("gradle"),
        _ => None,
    }
}

/// The short `lang` id the read card persists, keyed by canonical language id.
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

/// Derive the syntax-highlighting language from a filename or path, case
/// insensitively. Both path separators are recognized.
pub fn language_for_path(path: &str) -> Option<&'static str> {
    let extension = extension_for_path(path)?;
    LANGUAGE_EXTENSIONS
        .iter()
        .find_map(|(language, extensions)| {
            extensions
                .contains(&extension.as_str())
                .then_some(*language)
        })
}

/// Derive the Host read card's persisted `lang` hint from a read path's
/// extension. Unrecognized suffixes produce no hint and render as plain text.
pub fn read_lang_hint_for_path(path: &str) -> Option<&'static str> {
    let extension = extension_for_path(path)?;
    let canonical = language_for_path(path)?;
    read_lang_override(&extension).or_else(|| short_for_language(canonical))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_canonical_languages() {
        assert_eq!(language_for_path("src/main.RS"), Some("rust"));
        assert_eq!(language_for_path("C:\\dir\\main.PS1"), Some("powershell"));
        assert_eq!(language_for_path(".env"), Some("dotenv"));
        assert_eq!(language_for_path(".gitignore"), None);
        assert_eq!(language_for_path("Makefile"), None);
        assert_eq!(language_for_path("foo.makefile"), Some("make"));
    }

    #[test]
    fn projects_persisted_read_hints() {
        assert_eq!(read_lang_hint_for_path("x.tsx"), Some("tsx"));
        assert_eq!(read_lang_hint_for_path("x.tf"), Some("tf"));
        assert_eq!(read_lang_hint_for_path("x.hcl"), Some("hcl"));
        assert_eq!(read_lang_hint_for_path("x.ps1"), Some("ps1"));
        assert_eq!(read_lang_hint_for_path("x.py"), Some("py"));
        assert_eq!(read_lang_hint_for_path("x.pem"), None);
    }

    #[test]
    fn extension_table_is_unique_and_complete() {
        let expected = LANGUAGE_EXTENSIONS
            .iter()
            .map(|(_, e)| e.len())
            .sum::<usize>();
        assert_eq!(CODE_HIGHLIGHT_EXTENSIONS.len(), expected);
        let mut sorted = CODE_HIGHLIGHT_EXTENSIONS.to_vec();
        sorted.sort_unstable();
        let before = sorted.len();
        sorted.dedup();
        assert_eq!(sorted.len(), before);
    }
}
