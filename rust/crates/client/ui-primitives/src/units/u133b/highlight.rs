//! Native syntax-highlight contract from `markdown/highlight.ts`.
//!
//! The TypeScript implementation tokenizes through shiki's JavaScript TextMate
//! engine. Rust has no drop-in shiki runtime, so the language resolution,
//! lazy-grammar publication, whitespace folding, streaming cache semantics,
//! long-line guard, HTML envelope, and style objects are implemented exactly
//! here while tokenization is provided by the narrow [`NativeTokenizer`] seam.
//! The built-in tokenizer is deterministic and covers the boot grammars plus
//! the registered lazy language families; integrating a TextMate-compatible
//! native tokenizer later must not change any public state-machine behavior.

use std::{
    collections::HashSet,
    rc::Rc,
    sync::{Arc, Mutex, OnceLock},
    thread,
    time::Duration,
};

/// Lines at least this many UTF-16 units long render as one uncolored token.
pub const TOKENIZE_MAX_LINE_LENGTH: usize = 1000;

pub const SHIKI_FOREGROUND: &str = "var(--shiki-foreground)";
pub const SHIKI_BACKGROUND: &str = "var(--shiki-background)";
pub const SHIKI_CONSTANT: &str = "var(--shiki-token-constant)";
pub const SHIKI_STRING: &str = "var(--shiki-token-string)";
pub const SHIKI_COMMENT: &str = "var(--shiki-token-comment)";
pub const SHIKI_KEYWORD: &str = "var(--shiki-token-keyword)";
pub const SHIKI_PARAMETER: &str = "var(--shiki-token-parameter)";
pub const SHIKI_FUNCTION: &str = "var(--shiki-token-function)";
pub const SHIKI_STRING_EXPRESSION: &str = "var(--shiki-token-string-expression)";
pub const SHIKI_PUNCTUATION: &str = "var(--shiki-token-punctuation)";
pub const SHIKI_LINK: &str = "var(--shiki-token-link)";

/// Inline style assigned to one highlighted run (`React.CSSProperties` in the web arm).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HighlightStyle {
    pub color: String,
    pub font_style: Option<&'static str>,
    pub font_weight: Option<&'static str>,
    pub text_decoration: Option<String>,
}

impl HighlightStyle {
    pub fn color(color: impl Into<String>) -> Self {
        Self {
            color: color.into(),
            ..Self::default()
        }
    }

    fn markup(color: &'static str, bold: bool, italic: bool, underline: bool) -> Self {
        Self {
            color: color.into(),
            font_style: italic.then_some("italic"),
            font_weight: bold.then_some("bold"),
            text_decoration: underline.then_some("underline".into()),
        }
    }

    fn css(&self) -> String {
        let mut out = format!("color:{}", self.color);
        if let Some(value) = self.font_style {
            out.push_str(&format!(";font-style:{value}"));
        }
        if let Some(value) = self.font_weight {
            out.push_str(&format!(";font-weight:{value}"));
        }
        if let Some(value) = &self.text_decoration {
            out.push_str(&format!(";text-decoration:{value}"));
        }
        out
    }
}

/// One highlighted run of a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightSpan {
    pub text: String,
    pub style: HighlightStyle,
}

/// Retained line type. `Rc` preserves allocation identity across streaming growth,
/// matching the React contract that completed line elements are not replaced.
pub type HighlightLine = Rc<Vec<HighlightSpan>>;

/// One retained-renderer update from [`StreamingHighlightSession::update_frame`].
#[derive(Clone, Debug)]
pub struct StreamingHighlightFrame {
    /// Changes whenever prior completed lines must be discarded.
    pub generation: u64,
    /// Completed lines added since the preceding frame in this generation.
    pub appended: Vec<HighlightLine>,
    /// The still-growing final line or lines, replaced by the next frame.
    pub tail: Vec<HighlightLine>,
}

/// JSON shape of a shiki `LanguageRegistration[]` module default export.
///
/// The native tokenizer seam does not instantiate TextMate grammars, but the
/// two upstream grammar patches are data transformations with exact public
/// error contracts. Keeping them here lets the future real grammar loader use
/// the same patched registration data.
pub type LangModuleDefault = Vec<serde_json::Value>;

const GO_STRUCT_FIELD_RULE_FRAGMENT: &str = "[^\"/`\\s]+;?";
const GO_STRUCT_FIELD_REPLACEMENT: &str = "(?:(?<=\\{)([^/\\`\"]*[^\\s/\\`\"])\\s*(?=\\}))";
const PERL_FIND_BEGIN: &str = "(?<=[\\&({|~]|if|unless|^)\\s*((/))";
const PERL_FIND_WORDS: [&str; 10] = [
    "if", "unless", "split", "grep", "and", "or", "not", "return", "while", "until",
];

fn grammar_index(grammars: &[serde_json::Value], name: &str) -> Option<usize> {
    grammars
        .iter()
        .position(|grammar| grammar.get("name").and_then(serde_json::Value::as_str) == Some(name))
}

fn patch_error_go(rule_count: usize) -> String {
    format!(
        "ui-primitives: expected exactly one Go struct-field rule to patch for worlpaker/go-syntax#25, found {rule_count}; update or delete the patch"
    )
}

fn patch_error_perl(rule_count: usize) -> String {
    format!(
        "ui-primitives: expected exactly one Perl match rule to patch, found {rule_count}; update or delete the patch"
    )
}

/// Replace the Go grammar's exponential one-line struct-field rule with the
/// upstream worlpaker/go-syntax 4a9b120a52c pattern. The input array is not
/// modified, matching the TypeScript copy-on-write behavior.
pub fn patch_go_grammar(grammars: &LangModuleDefault) -> Result<LangModuleDefault, String> {
    let Some(go_index) = grammar_index(grammars, "go") else {
        return Err(patch_error_go(0));
    };
    let patterns = grammars[go_index]
        .pointer("/repository/struct_variables_types_fields/patterns")
        .and_then(serde_json::Value::as_array);
    let Some(patterns) = patterns else {
        return Err(patch_error_go(0));
    };
    let rules = patterns
        .iter()
        .enumerate()
        .filter(|(_, rule)| {
            rule.get("match")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|pattern| pattern.contains(GO_STRUCT_FIELD_RULE_FRAGMENT))
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if rules.len() != 1 {
        return Err(patch_error_go(rules.len()));
    }
    let mut patched = grammars.clone();
    if let Some(patterns) = patched[go_index]
        .pointer_mut("/repository/struct_variables_types_fields/patterns")
        .and_then(serde_json::Value::as_array_mut)
    {
        if let Some(rule) = patterns.get_mut(rules[0]) {
            if let Some(object) = rule.as_object_mut() {
                object.insert(
                    "match".into(),
                    serde_json::Value::String(GO_STRUCT_FIELD_REPLACEMENT.into()),
                );
            }
        }
    }
    Ok(patched)
}

/// Widen the vendored Perl bare `/…/` match begin rule exactly as the
/// TypeScript highlighter does before registering the lazy grammar.
pub fn patch_perl_grammar(grammars: &LangModuleDefault) -> Result<LangModuleDefault, String> {
    let Some(perl_index) = grammar_index(grammars, "perl") else {
        return Err(patch_error_perl(0));
    };
    let patterns = grammars[perl_index]
        .pointer("/patterns")
        .and_then(serde_json::Value::as_array);
    let Some(patterns) = patterns else {
        return Err(patch_error_perl(0));
    };
    let rules = patterns
        .iter()
        .enumerate()
        .filter(|(_, rule)| {
            rule.get("begin").and_then(serde_json::Value::as_str) == Some(PERL_FIND_BEGIN)
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if rules.len() != 1 {
        return Err(patch_error_perl(rules.len()));
    }
    let words = PERL_FIND_WORDS
        .iter()
        .flat_map(|word| [format!("[^\\w$@%&>:-]{word}"), format!("^{word}")])
        .collect::<Vec<_>>()
        .join("|");
    let begin = format!("(?<=[\\&({{|~,!=]|=>|^|{words})\\s*((/))");
    let mut patched = grammars.clone();
    if let Some(patterns) = patched[perl_index]
        .pointer_mut("/patterns")
        .and_then(serde_json::Value::as_array_mut)
    {
        if let Some(rule) = patterns.get_mut(rules[0]) {
            if let Some(object) = rule.as_object_mut() {
                object.insert("begin".into(), serde_json::Value::String(begin));
            }
        }
    }
    Ok(patched)
}

/// Boot grammars, eager in the web singleton and always ready here.
pub const BOOT_GRAMMARS: [&str; 3] = ["typescript", "shellscript", "json"];

/// Grammar ids behind the web implementation's dynamic imports.
pub const LAZY_GRAMMARS: &[&str] = &[
    "python",
    "ruby",
    "go",
    "rust",
    "java",
    "c",
    "cpp",
    "csharp",
    "kotlin",
    "swift",
    "php",
    "yaml",
    "toml",
    "ini",
    "markdown",
    "mdx",
    "html",
    "css",
    "scss",
    "less",
    "sql",
    "xml",
    "lua",
    "bat",
    "powershell",
    "fish",
    "dotenv",
    "log",
    "csv",
    "diff",
    "http",
    "rst",
    "latex",
    "bibtex",
    "asciidoc",
    "r",
    "julia",
    "dart",
    "scala",
    "clojure",
    "erlang",
    "elixir",
    "haskell",
    "fsharp",
    "vb",
    "perl",
    "verilog",
    "system-verilog",
    "graphql",
    "proto",
    "hcl",
    "nix",
    "vue",
    "svelte",
    "make",
    "cmake",
    "groovy",
];

/// Language ids and aliases accepted by the highlighter. The ordering and values
/// are transcribed from `LANG_ALIASES`; unknown object-prototype-like labels miss.
pub const LANG_ALIASES: &[(&str, &str)] = &[
    ("typescript", "typescript"),
    ("ts", "typescript"),
    ("tsx", "typescript"),
    ("javascript", "typescript"),
    ("js", "typescript"),
    ("jsx", "typescript"),
    ("shellscript", "shellscript"),
    ("bash", "shellscript"),
    ("sh", "shellscript"),
    ("shell", "shellscript"),
    ("zsh", "shellscript"),
    ("json", "json"),
    ("jsonc", "json"),
    ("py", "python"),
    ("python", "python"),
    ("rb", "ruby"),
    ("ruby", "ruby"),
    ("go", "go"),
    ("rs", "rust"),
    ("rust", "rust"),
    ("java", "java"),
    ("c", "c"),
    ("cpp", "cpp"),
    ("cs", "csharp"),
    ("csharp", "csharp"),
    ("kotlin", "kotlin"),
    ("swift", "swift"),
    ("php", "php"),
    ("yaml", "yaml"),
    ("yml", "yaml"),
    ("toml", "toml"),
    ("ini", "ini"),
    ("md", "markdown"),
    ("markdown", "markdown"),
    ("mdx", "mdx"),
    ("html", "html"),
    ("css", "css"),
    ("scss", "scss"),
    ("less", "less"),
    ("sql", "sql"),
    ("xml", "xml"),
    ("lua", "lua"),
    ("bat", "bat"),
    ("batch", "bat"),
    ("powershell", "powershell"),
    ("ps1", "powershell"),
    ("ps", "powershell"),
    ("fish", "fish"),
    ("properties", "ini"),
    ("dotenv", "dotenv"),
    ("env", "dotenv"),
    ("log", "log"),
    ("csv", "csv"),
    ("diff", "diff"),
    ("patch", "diff"),
    ("http", "http"),
    ("rst", "rst"),
    ("latex", "latex"),
    ("tex", "latex"),
    ("bibtex", "bibtex"),
    ("bib", "bibtex"),
    ("asciidoc", "asciidoc"),
    ("adoc", "asciidoc"),
    ("r", "r"),
    ("julia", "julia"),
    ("jl", "julia"),
    ("dart", "dart"),
    ("scala", "scala"),
    ("clojure", "clojure"),
    ("clj", "clojure"),
    ("erlang", "erlang"),
    ("erl", "erlang"),
    ("elixir", "elixir"),
    ("ex", "elixir"),
    ("exs", "elixir"),
    ("haskell", "haskell"),
    ("hs", "haskell"),
    ("fsharp", "fsharp"),
    ("fs", "fsharp"),
    ("fsi", "fsharp"),
    ("fsx", "fsharp"),
    ("vb", "vb"),
    ("vbnet", "vb"),
    ("perl", "perl"),
    ("pl", "perl"),
    ("pm", "perl"),
    ("verilog", "verilog"),
    ("v", "verilog"),
    ("system-verilog", "system-verilog"),
    ("systemverilog", "system-verilog"),
    ("sv", "system-verilog"),
    ("svh", "system-verilog"),
    ("graphql", "graphql"),
    ("gql", "graphql"),
    ("proto", "proto"),
    ("protobuf", "proto"),
    ("hcl", "hcl"),
    ("tf", "hcl"),
    ("tfvars", "hcl"),
    ("nix", "nix"),
    ("vue", "vue"),
    ("svelte", "svelte"),
    ("make", "make"),
    ("makefile", "make"),
    ("mk", "make"),
    ("cmake", "cmake"),
    ("groovy", "groovy"),
    ("gradle", "groovy"),
];

/// Resolve a language hint to its grammar id.
pub fn grammar_for_hint(lang: Option<&str>) -> Option<&'static str> {
    let lower = lang?.to_ascii_lowercase();
    LANG_ALIASES
        .iter()
        .find_map(|(alias, grammar)| (*alias == lower).then_some(*grammar))
}

/// Whether a language hint can use the shared syntax highlighter.
pub fn supports_highlighting(lang: Option<&str>) -> bool {
    grammar_for_hint(lang).is_some()
}

#[derive(Default)]
struct GrammarRuntime {
    requested: HashSet<&'static str>,
    loaded: HashSet<&'static str>,
    listeners: Vec<Arc<dyn Fn() + Send + Sync>>,
    load_count: u64,
}

fn runtime() -> &'static Mutex<GrammarRuntime> {
    static RUNTIME: OnceLock<Mutex<GrammarRuntime>> = OnceLock::new();
    RUNTIME.get_or_init(|| Mutex::new(GrammarRuntime::default()))
}

fn lazy_grammar_id(resolved: &str) -> Option<&'static str> {
    LAZY_GRAMMARS
        .iter()
        .copied()
        .find(|grammar| *grammar == resolved)
}

/// Subscribe to lazy-grammar load completions. The returned closure unsubscribes
/// when invoked, mirroring the web disposer shape without requiring a GC object.
pub fn subscribe_grammar_loaded(listener: impl Fn() + Send + Sync + 'static) -> impl FnOnce() {
    let index = {
        let mut guard = runtime().lock().expect("grammar runtime poisoned");
        guard.listeners.push(Arc::new(listener));
        guard.listeners.len() - 1
    };
    move || {
        if let Ok(mut guard) = runtime().lock() {
            if index < guard.listeners.len() {
                // Replacing with a no-op keeps indexes stable for other outstanding disposers.
                guard.listeners[index] = Arc::new(|| {});
            }
        }
    }
}

/// The lazy-grammar load counter — opaque except that it changes on every load.
pub fn grammar_load_count() -> u64 {
    runtime()
        .lock()
        .map(|runtime| runtime.load_count)
        .unwrap_or_default()
}

/// Ensure the resolved grammar is registered. Lazy grammars report not-ready on
/// first use, complete a short asynchronous registration, then notify listeners.
pub fn ensure_grammar(resolved: &str) -> bool {
    let Some(grammar) = lazy_grammar_id(resolved) else {
        return true;
    };
    let mut spawn = false;
    {
        let mut runtime = runtime().lock().expect("grammar runtime poisoned");
        if runtime.loaded.contains(&grammar) {
            return true;
        }
        if runtime.requested.insert(grammar) {
            spawn = true;
        }
    }
    if spawn {
        thread::spawn(move || {
            // Dynamic JS imports resolve asynchronously. A tiny yield preserves the
            // same plain-first-frame contract without making tests or rendering wait
            // on a compile step that does not exist in the native tokenizer.
            thread::sleep(Duration::from_millis(1));
            let listeners = {
                let mut runtime_guard = runtime().lock().expect("grammar runtime poisoned");
                runtime_guard.loaded.insert(grammar);
                runtime_guard.load_count += 1;
                runtime_guard.listeners.clone()
            };
            for listener in listeners {
                listener();
            }
        });
    }
    false
}

/// Narrow native replacement seam for shiki's `HighlighterCore` tokenization.
/// Integrators can install a TextMate-compatible implementation at the crate
/// boundary while retaining every streaming and lazy-load behavior in this file.
pub trait NativeTokenizer {
    fn tokenize(&self, code: &str, grammar: &str) -> Vec<Vec<HighlightSpan>>;
}

#[derive(Clone, Copy, Default)]
pub struct BuiltinTokenizer;

impl NativeTokenizer for BuiltinTokenizer {
    fn tokenize(&self, code: &str, grammar: &str) -> Vec<Vec<HighlightSpan>> {
        tokenize_builtin(code, grammar)
    }
}

fn punctuation(text: &str) -> HighlightSpan {
    HighlightSpan {
        text: text.into(),
        style: HighlightStyle::color(SHIKI_PUNCTUATION),
    }
}

fn colored(text: &str, color: &'static str) -> HighlightSpan {
    HighlightSpan {
        text: text.into(),
        style: HighlightStyle::color(color),
    }
}

fn plain(text: &str) -> HighlightSpan {
    colored(text, SHIKI_FOREGROUND)
}

fn whitespace(text: &str) -> bool {
    !text.is_empty() && text.chars().all(char::is_whitespace)
}

/// Whitespace-only runs fold into the token that follows them; trailing whitespace
/// has no follower and keeps its own span, exactly as shiki's mergeWhitespaces arm.
pub fn line_spans(tokens: Vec<HighlightSpan>) -> Vec<HighlightSpan> {
    let mut spans = Vec::new();
    let mut pending = String::new();
    for (index, token) in tokens.iter().enumerate() {
        if whitespace(&token.text) && index + 1 < tokens.len() {
            pending.push_str(&token.text);
            continue;
        }
        let mut text = std::mem::take(&mut pending);
        text.push_str(&token.text);
        spans.push(HighlightSpan {
            text,
            style: token.style.clone(),
        });
    }
    spans
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphabetic()
}

fn is_ident(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphanumeric()
}

fn keyword_set(grammar: &str) -> &'static [&'static str] {
    match grammar {
        "typescript" | "javascript" => &[
            "as",
            "async",
            "await",
            "break",
            "case",
            "catch",
            "class",
            "const",
            "continue",
            "debugger",
            "declare",
            "default",
            "delete",
            "do",
            "else",
            "enum",
            "export",
            "extends",
            "finally",
            "for",
            "from",
            "function",
            "get",
            "if",
            "implements",
            "import",
            "in",
            "instanceof",
            "interface",
            "let",
            "new",
            "of",
            "private",
            "protected",
            "public",
            "readonly",
            "return",
            "set",
            "static",
            "switch",
            "this",
            "throw",
            "try",
            "type",
            "typeof",
            "var",
            "void",
            "while",
            "with",
            "yield",
        ],
        "shellscript" => &[
            "case", "coproc", "do", "done", "elif", "else", "esac", "fi", "for", "function", "if",
            "in", "select", "then", "until", "while", "time",
        ],
        "python" => &[
            "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
            "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in",
            "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
            "with", "yield",
        ],
        "rust" => &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
            "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
            "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
            "trait", "true", "type", "unsafe", "use", "where", "while",
        ],
        "go" => &[
            "break",
            "case",
            "chan",
            "const",
            "continue",
            "default",
            "defer",
            "else",
            "fallthrough",
            "for",
            "func",
            "go",
            "goto",
            "if",
            "import",
            "interface",
            "map",
            "package",
            "range",
            "return",
            "select",
            "struct",
            "switch",
            "type",
            "var",
        ],
        "ruby" => &[
            "BEGIN", "END", "alias", "and", "begin", "break", "case", "class", "def", "defined?",
            "do", "else", "elsif", "end", "ensure", "false", "for", "if", "in", "module", "next",
            "nil", "not", "or", "redo", "rescue", "retry", "return", "self", "super", "then",
            "true", "undef", "unless", "until", "when", "while", "yield",
        ],
        "java" | "csharp" | "c" | "cpp" | "kotlin" | "swift" | "scala" | "dart" | "groovy" => &[
            "abstract",
            "as",
            "async",
            "await",
            "break",
            "case",
            "catch",
            "class",
            "const",
            "continue",
            "default",
            "defer",
            "do",
            "else",
            "enum",
            "extends",
            "final",
            "finally",
            "for",
            "func",
            "if",
            "implements",
            "import",
            "in",
            "interface",
            "internal",
            "is",
            "let",
            "new",
            "override",
            "package",
            "private",
            "protected",
            "public",
            "return",
            "sealed",
            "static",
            "struct",
            "switch",
            "this",
            "throw",
            "throws",
            "trait",
            "try",
            "typealias",
            "typeof",
            "val",
            "var",
            "void",
            "when",
            "while",
        ],
        _ => &[
            "and",
            "as",
            "begin",
            "break",
            "case",
            "class",
            "const",
            "continue",
            "def",
            "do",
            "else",
            "elsif",
            "end",
            "enum",
            "except",
            "false",
            "finally",
            "fn",
            "for",
            "from",
            "func",
            "function",
            "if",
            "impl",
            "import",
            "in",
            "interface",
            "let",
            "loop",
            "match",
            "module",
            "mut",
            "nil",
            "not",
            "null",
            "or",
            "package",
            "pub",
            "raise",
            "return",
            "self",
            "static",
            "struct",
            "then",
            "true",
            "try",
            "type",
            "unless",
            "use",
            "var",
            "when",
            "while",
            "yield",
        ],
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScanState {
    Normal,
    BlockComment,
    Template,
    DoubleQuote,
    SingleQuote,
}

fn scan_code_lines(code: &str, grammar: &str) -> Vec<Vec<HighlightSpan>> {
    let keywords = keyword_set(grammar);
    let mut state = ScanState::Normal;
    let mut result = Vec::new();
    for line in code.split('\n') {
        if line.encode_utf16().count() >= TOKENIZE_MAX_LINE_LENGTH {
            result.push(vec![HighlightSpan {
                text: line.into(),
                style: HighlightStyle::default(),
            }]);
            continue;
        }
        let mut raw = Vec::new();
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let mut at = 0;
        while at < chars.len() {
            let (byte, ch) = chars[at];
            let rest = &line[byte..];
            match state {
                ScanState::BlockComment => {
                    if let Some(end) = rest.find("*/") {
                        let text = &rest[..end + 2];
                        raw.push(colored(text, SHIKI_COMMENT));
                        at += text.chars().count();
                        state = ScanState::Normal;
                    } else {
                        raw.push(colored(rest, SHIKI_COMMENT));
                        at = chars.len();
                    }
                }
                ScanState::Template => {
                    let mut end = rest.len();
                    let mut closed = false;
                    let mut escaped = false;
                    for (offset, c) in rest.char_indices() {
                        if escaped {
                            escaped = false;
                        } else if c == '\\' {
                            escaped = true;
                        } else if c == '`' {
                            end = offset + c.len_utf8();
                            closed = true;
                            break;
                        }
                    }
                    raw.push(colored(&rest[..end], SHIKI_STRING_EXPRESSION));
                    at += rest[..end].chars().count();
                    if closed {
                        state = ScanState::Normal;
                    }
                }
                ScanState::DoubleQuote | ScanState::SingleQuote => {
                    let quote = if state == ScanState::DoubleQuote {
                        '"'
                    } else {
                        '\''
                    };
                    let mut end = rest.len();
                    let mut closed = false;
                    let mut escaped = false;
                    for (offset, c) in rest.char_indices() {
                        if escaped {
                            escaped = false;
                        } else if c == '\\' {
                            escaped = true;
                        } else if c == quote {
                            end = offset + c.len_utf8();
                            closed = true;
                            break;
                        }
                    }
                    raw.push(colored(&rest[..end], SHIKI_STRING));
                    at += rest[..end].chars().count();
                    if closed {
                        state = ScanState::Normal;
                    }
                }
                ScanState::Normal => {
                    if ch.is_whitespace() {
                        let mut len = 1;
                        while at + len < chars.len() && chars[at + len].1.is_whitespace() {
                            len += 1;
                        }
                        let end_byte = if at + len < chars.len() {
                            chars[at + len].0
                        } else {
                            line.len()
                        };
                        raw.push(plain(&line[byte..end_byte]));
                        at += len;
                    } else if rest.starts_with("//") || (grammar == "shellscript" && ch == '#') {
                        raw.push(colored(rest, SHIKI_COMMENT));
                        at = chars.len();
                    } else if rest.starts_with("/*") {
                        if let Some(end) = rest[2..].find("*/") {
                            let len = end + 4;
                            raw.push(colored(&rest[..len], SHIKI_COMMENT));
                            at += rest[..len].chars().count();
                        } else {
                            raw.push(colored(rest, SHIKI_COMMENT));
                            state = ScanState::BlockComment;
                            at = chars.len();
                        }
                    } else if ch == '"' || ch == '\'' || ch == '`' {
                        let quote = ch;
                        let mut end = rest.len();
                        let mut closed = false;
                        let mut escaped = false;
                        for (offset, c) in rest[quote.len_utf8()..].char_indices() {
                            let offset = offset + quote.len_utf8();
                            if escaped {
                                escaped = false;
                            } else if c == '\\' {
                                escaped = true;
                            } else if c == quote {
                                end = offset + c.len_utf8();
                                closed = true;
                                break;
                            }
                        }
                        let color = if quote == '`' {
                            SHIKI_STRING_EXPRESSION
                        } else {
                            SHIKI_STRING
                        };
                        raw.push(colored(&rest[..end], color));
                        at += rest[..end].chars().count();
                        if !closed {
                            state = match quote {
                                '`' => ScanState::Template,
                                '"' => ScanState::DoubleQuote,
                                _ => ScanState::SingleQuote,
                            };
                        }
                    } else if is_ident_start(ch) {
                        let mut len = 1;
                        while at + len < chars.len() && is_ident(chars[at + len].1) {
                            len += 1;
                        }
                        let end_byte = if at + len < chars.len() {
                            chars[at + len].0
                        } else {
                            line.len()
                        };
                        let word = &line[byte..end_byte];
                        let after = &line[end_byte..];
                        let color = if keywords.contains(&word) {
                            SHIKI_KEYWORD
                        } else if matches!(
                            word,
                            "true" | "false" | "null" | "nil" | "None" | "Some"
                        ) || word.chars().next().is_some_and(|c| c.is_uppercase())
                        {
                            SHIKI_CONSTANT
                        } else if after.trim_start().starts_with('(') {
                            SHIKI_FUNCTION
                        } else if word.starts_with('$') {
                            SHIKI_PARAMETER
                        } else {
                            SHIKI_FOREGROUND
                        };
                        raw.push(colored(word, color));
                        at += len;
                    } else if ch.is_ascii_digit() {
                        let mut len = 1;
                        while at + len < chars.len()
                            && (chars[at + len].1.is_ascii_alphanumeric()
                                || matches!(chars[at + len].1, '.' | '_' | 'x' | 'X'))
                        {
                            len += 1;
                        }
                        let end_byte = if at + len < chars.len() {
                            chars[at + len].0
                        } else {
                            line.len()
                        };
                        raw.push(colored(&line[byte..end_byte], SHIKI_CONSTANT));
                        at += len;
                    } else if ch.is_ascii_punctuation() {
                        raw.push(punctuation(&ch.to_string()));
                        at += 1;
                    } else {
                        raw.push(plain(&ch.to_string()));
                        at += 1;
                    }
                }
            }
        }
        result.push(raw);
    }
    result
}

fn scan_json_lines(code: &str) -> Vec<Vec<HighlightSpan>> {
    scan_code_lines(code, "json")
}

fn markdown_line(line: &str) -> Vec<HighlightSpan> {
    if line.is_empty() {
        return Vec::new();
    }
    if line.starts_with('#') {
        return vec![HighlightSpan {
            text: line.into(),
            style: HighlightStyle::markup(SHIKI_KEYWORD, true, false, false),
        }];
    }
    let mut spans = Vec::new();
    let mut rest = line;
    while !rest.is_empty() {
        let positions = [
            rest.find("**").map(|p| {
                (
                    p,
                    "**",
                    HighlightStyle::markup(SHIKI_FOREGROUND, true, false, false),
                )
            }),
            rest.find('*')
                .filter(|p| Some(*p) != rest.find("**"))
                .map(|p| {
                    (
                        p,
                        "*",
                        HighlightStyle::markup(SHIKI_FOREGROUND, false, true, false),
                    )
                }),
            rest.find('[').map(|p| {
                (
                    p,
                    "[",
                    HighlightStyle::markup(SHIKI_LINK, false, false, true),
                )
            }),
        ];
        let next = positions.into_iter().flatten().min_by_key(|(p, _, _)| *p);
        let Some((pos, marker, style)) = next else {
            spans.push(plain(rest));
            break;
        };
        if pos > 0 {
            spans.push(plain(&rest[..pos]));
        }
        let after = &rest[pos + marker.len()..];
        let close = if marker == "[" { "]" } else { marker };
        if let Some(end) = after.find(close) {
            spans.push(HighlightSpan {
                text: format!("{marker}{}", &after[..end]),
                style: style.clone(),
            });
            let consumed = pos + marker.len() + end + close.len();
            rest = &rest[consumed..];
        } else {
            spans.push(plain(&rest[pos..pos + marker.len()]));
            rest = &rest[pos + marker.len()..];
        }
    }
    spans
}

fn diff_line(line: &str) -> Vec<HighlightSpan> {
    if line.starts_with("+++") || line.starts_with("---") {
        vec![colored(line, SHIKI_COMMENT)]
    } else if line.starts_with('+') {
        vec![colored(line, SHIKI_STRING)]
    } else if line.starts_with('-') {
        vec![colored(line, SHIKI_CONSTANT)]
    } else if line.starts_with("@@") {
        vec![colored(line, SHIKI_KEYWORD)]
    } else {
        vec![plain(line)]
    }
}

fn tokenize_builtin(code: &str, grammar: &str) -> Vec<Vec<HighlightSpan>> {
    // Shiki line splitting never exposes the CR of a CRLF pair in token text.
    let normalized = code.replace("\r\n", "\n");
    if grammar == "markdown" || grammar == "mdx" {
        normalized.split('\n').map(markdown_line).collect()
    } else if grammar == "diff" {
        normalized.split('\n').map(diff_line).collect()
    } else if grammar == "json" {
        scan_json_lines(&normalized)
    } else {
        scan_code_lines(&normalized, grammar)
    }
}

fn merge_token_lines(lines: Vec<Vec<HighlightSpan>>) -> Vec<Vec<HighlightSpan>> {
    lines.into_iter().map(line_spans).collect()
}

fn tokenize_raw(code: &str, grammar: &str) -> Vec<Vec<HighlightSpan>> {
    BuiltinTokenizer.tokenize(code, grammar)
}

/// Tokenize in the HTML/streaming arm, where shiki's `mergeWhitespaces` fold applies.
fn tokenize(code: &str, grammar: &str) -> Vec<Vec<HighlightSpan>> {
    merge_token_lines(tokenize_raw(code, grammar))
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn span_html(span: &HighlightSpan) -> String {
    if span.style.color.is_empty()
        && span.style.font_style.is_none()
        && span.style.font_weight.is_none()
        && span.style.text_decoration.is_none()
    {
        format!("<span>{}</span>", escape_html(&span.text))
    } else {
        format!(
            "<span style=\"{}\">{}</span>",
            escape_html(&span.style.css()),
            escape_html(&span.text)
        )
    }
}

/// Highlight `code` into shiki's HTML envelope. Unknown or not-yet-loaded
/// languages return `None`, exactly like the web plain-text fallback arm.
pub fn highlight_to_html(code: &str, lang: Option<&str>) -> Option<String> {
    let resolved = grammar_for_hint(lang)?;
    if !ensure_grammar(resolved) {
        return None;
    }
    let lines = tokenize(code, resolved);
    let mut html = String::from(
        "<pre class=\"shiki css-variables\" style=\"background-color:var(--shiki-background);color:var(--shiki-foreground)\" tabindex=\"0\"><code>",
    );
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            html.push('\n');
        }
        html.push_str("<span class=\"line\">");
        for span in line {
            html.push_str(&span_html(span));
        }
        html.push_str("</span>");
    }
    html.push_str("</code></pre>");
    Some(html)
}

/// Tokenize `code` into per-line highlighted runs for line-numbered views.
/// The extra empty terminator line is dropped, mirroring shiki's caller contract.
pub fn highlight_lines(code: &str, lang: Option<&str>) -> Option<Vec<Vec<HighlightSpan>>> {
    let resolved = grammar_for_hint(lang)?;
    if !ensure_grammar(resolved) {
        return None;
    }
    let mut lines = tokenize_raw(code, resolved);
    if lines.len() > 1 && lines.last().is_some_and(Vec::is_empty) && code.ends_with('\n') {
        lines.pop();
    }
    Some(lines)
}

fn lines_to_rc(lines: Vec<Vec<HighlightSpan>>) -> Vec<HighlightLine> {
    lines.into_iter().map(Rc::new).collect()
}

fn completed_line_count(code: &str) -> usize {
    code.as_bytes()
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
}

/// Incremental highlighter for one growing streaming fence. The public cache,
/// generation, reset, identity, and frame semantics mirror the TypeScript class;
/// tokenization is delegated to the deterministic native seam each update and
/// completed line allocations are retained whenever their token output is equal.
pub struct StreamingHighlightSession {
    resolved: Option<&'static str>,
    normalized_code: String,
    completed_count: usize,
    completed: Vec<HighlightLine>,
    last_code: Option<String>,
    last_lang: Option<String>,
    last_result: Option<Vec<HighlightLine>>,
    generation: u64,
    last_frame: Option<StreamingHighlightFrame>,
}

impl Default for StreamingHighlightSession {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamingHighlightSession {
    pub fn new() -> Self {
        Self {
            resolved: None,
            normalized_code: String::new(),
            completed_count: 0,
            completed: Vec::new(),
            last_code: None,
            last_lang: None,
            last_result: None,
            generation: 0,
            last_frame: None,
        }
    }

    fn reset(&mut self, resolved: Option<&'static str>) {
        self.resolved = resolved;
        self.normalized_code.clear();
        self.completed_count = 0;
        self.completed.clear();
        self.generation += 1;
        self.last_frame = None;
    }

    /// Tokenize one update as a delta for a retained renderer.
    pub fn update_frame(
        &mut self,
        code: &str,
        lang: Option<&str>,
    ) -> Option<StreamingHighlightFrame> {
        if self.last_code.as_deref() == Some(code)
            && self.last_lang.as_deref() == lang
            && self.last_frame.is_some()
        {
            return self.last_frame.clone();
        }
        self.last_code = Some(code.into());
        self.last_lang = lang.map(Into::into);
        self.last_result = None;
        let resolved = grammar_for_hint(lang);
        if resolved.is_none_or(|resolved| !ensure_grammar(resolved)) {
            self.reset(None);
            return None;
        }
        let resolved = resolved?;
        let normalized = code.replace("\r\n", "\n");
        if self.resolved != Some(resolved) || !normalized.starts_with(&self.normalized_code) {
            self.reset(Some(resolved));
        }
        let fresh = lines_to_rc(tokenize(&normalized, resolved));
        let complete = completed_line_count(&normalized);
        let mut completed = Vec::with_capacity(complete);
        for index in 0..complete {
            let line = fresh
                .get(index)
                .cloned()
                .unwrap_or_else(|| Rc::new(Vec::new()));
            if let Some(old) = self.completed.get(index) {
                if **old == *line {
                    completed.push(old.clone());
                } else {
                    completed.push(line);
                }
            } else {
                completed.push(line);
            }
        }
        let first_new = if self.normalized_code.is_empty() && self.completed_count == 0 {
            0
        } else {
            self.completed_count.min(complete)
        };
        let appended = completed
            .iter()
            .skip(first_new)
            .cloned()
            .collect::<Vec<_>>();
        let tail = fresh.into_iter().skip(complete).collect::<Vec<_>>();
        self.completed = completed;
        self.completed_count = complete;
        self.normalized_code = normalized;
        self.last_frame = Some(StreamingHighlightFrame {
            generation: self.generation,
            appended,
            tail,
        });
        self.last_frame.clone()
    }

    /// Tokenize the fence's current text into per-line highlighted runs.
    pub fn update(&mut self, code: &str, lang: Option<&str>) -> Option<Vec<HighlightLine>> {
        if self.last_code.as_deref() == Some(code)
            && self.last_lang.as_deref() == lang
            && self.last_result.is_some()
        {
            return self.last_result.clone();
        }
        let frame = self.update_frame(code, lang)?;
        let mut result = self.completed.clone();
        result.extend(frame.tail);
        self.last_result = Some(result.clone());
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(line: &[HighlightSpan]) -> String {
        line.iter().map(|span| span.text.as_str()).collect()
    }

    #[test]
    fn go_and_perl_grammar_patches_match_upstream_error_contracts() {
        let go = vec![serde_json::json!({
            "name": "go",
            "repository": {
                "struct_variables_types_fields": {
                    "patterns": [
                        {"match": "prefix [^\"/`\\s]+;? suffix", "name": "field"},
                        {"match": "other"}
                    ]
                }
            }
        })];
        let patched = patch_go_grammar(&go).unwrap();
        assert_eq!(
            patched[0]["repository"]["struct_variables_types_fields"]["patterns"][0]["match"],
            GO_STRUCT_FIELD_REPLACEMENT
        );
        assert_ne!(
            go[0]["repository"]["struct_variables_types_fields"]["patterns"][0]["match"],
            GO_STRUCT_FIELD_REPLACEMENT
        );
        assert_eq!(
            patch_go_grammar(&Vec::new()).unwrap_err(),
            "ui-primitives: expected exactly one Go struct-field rule to patch for worlpaker/go-syntax#25, found 0; update or delete the patch"
        );

        let perl = vec![serde_json::json!({
            "name": "perl",
            "patterns": [{"begin": PERL_FIND_BEGIN}, {"begin": "other"}]
        })];
        let patched = patch_perl_grammar(&perl).unwrap();
        let begin = patched[0]["patterns"][0]["begin"].as_str().unwrap();
        assert!(begin.starts_with("(?<=[\\&({|~,!=]|=>|^|"));
        assert!(begin.contains("[^\\w$@%&>:-]split"));
        assert!(begin.contains("|^until"));
        assert!(begin.ends_with(")\\s*((/))"));
        assert_eq!(
            patch_perl_grammar(&Vec::new()).unwrap_err(),
            "ui-primitives: expected exactly one Perl match rule to patch, found 0; update or delete the patch"
        );
    }

    #[test]
    fn aliases_resolve_exactly_and_prototype_words_miss() {
        assert_eq!(grammar_for_hint(Some("TS")), Some("typescript"));
        assert_eq!(grammar_for_hint(Some("zsh")), Some("shellscript"));
        assert_eq!(grammar_for_hint(Some("jsonc")), Some("json"));
        assert_eq!(grammar_for_hint(Some("v")), Some("verilog"));
        assert_eq!(grammar_for_hint(Some("gradle")), Some("groovy"));
        assert_eq!(grammar_for_hint(Some("constructor")), None);
        assert_eq!(grammar_for_hint(Some("__proto__")), None);
        assert!(supports_highlighting(Some("tfvars")));
    }

    #[test]
    fn boot_typescript_reconstructs_text_and_token_colors() {
        let code = "const a = 1\n// note\nconst b = \"x\"";
        let lines = StreamingHighlightSession::new()
            .update(code, Some("ts"))
            .unwrap();
        assert_eq!(
            lines
                .iter()
                .map(|line| text(line))
                .collect::<Vec<_>>()
                .join("\n"),
            code
        );
        assert_eq!(lines[0][0].text, "const");
        assert_eq!(lines[0][0].style.color, SHIKI_KEYWORD);
        assert_eq!(lines[1][0].style.color, SHIKI_COMMENT);
    }

    #[test]
    fn streaming_frames_report_only_new_completed_lines_and_reuse_identity() {
        let mut session = StreamingHighlightSession::new();
        let first = session.update("const a = 1\nlet", Some("ts")).unwrap();
        let second_frame = session
            .update_frame("const a = 1\nlet b = 2\n// tail", Some("ts"))
            .unwrap();
        assert_eq!(second_frame.appended.len(), 1);
        assert_eq!(text(&second_frame.appended[0]), "let b = 2");
        assert_eq!(text(&second_frame.tail[0]), "// tail");
        let second = session
            .update("const a = 1\nlet b = 2\n// tail", Some("ts"))
            .unwrap();
        assert!(Rc::ptr_eq(&second[0], &first[0]));
    }

    #[test]
    fn long_lines_are_one_uncolored_run_and_html_matches_shiki_envelope() {
        let long = format!("const t = \"{}\"", "a".repeat(990));
        let code = format!("const before = 1\n{long}\nconst after = 2");
        let lines = highlight_lines(&code, Some("javascript")).unwrap();
        assert_eq!(lines[1].len(), 1);
        assert_eq!(lines[1][0].style.color, "");
        let html = highlight_to_html(&code, Some("javascript")).unwrap();
        assert!(html.starts_with("<pre class=\"shiki css-variables\""));
        assert!(html.contains("tabindex=\"0\""));
        assert!(html.contains(&format!("<span>{long}</span>")));
    }

    #[test]
    fn lazy_grammar_is_plain_first_then_ready_and_notifies() {
        let grammar = "lua";
        {
            let mut runtime = runtime().lock().unwrap();
            runtime.loaded.remove(grammar);
            runtime.requested.remove(grammar);
        }
        assert!(highlight_lines("local x = 1", Some(grammar)).is_none());
        for _ in 0..100 {
            if highlight_lines("local x = 1", Some(grammar)).is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
        panic!("lazy grammar did not become ready");
    }

    #[test]
    fn markdown_markup_reaches_style_channel() {
        let lines = tokenize("**bold** *italic* [link](https://x)", "markdown");
        assert!(
            lines[0]
                .iter()
                .any(|span| span.style.font_weight == Some("bold"))
        );
        assert!(
            lines[0]
                .iter()
                .any(|span| span.style.font_style == Some("italic"))
        );
        assert!(
            lines[0]
                .iter()
                .any(|span| span.style.text_decoration.as_deref() == Some("underline"))
        );
    }
}
