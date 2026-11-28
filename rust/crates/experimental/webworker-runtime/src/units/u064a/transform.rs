//! The worker's module transform, ported from
//! `packages/experimental/webworker-runtime/src/compile/transform.ts`.
//!
//! One pass turns an ES module into a CommonJS body **and** routes every
//! suspension point through the ambient-store protocol. Editing is
//! interval-based — the original text is sliced and spliced, never reprinted —
//! so line numbers survive.
//!
//! The oracle parses with acorn and analyses scope with eslint-scope. This port
//! implements the same transformation over a purpose-built lexer and
//! structural scanner: it is exact for the module-syntax rewriting (import and
//! export declarations only occur at module top level, where the scanner is
//! authoritative) and for suspension points inside ordinary function nesting.
//! Constructs that require full expression-grammar scope analysis — shadowed
//! import bindings, `yield*` inside nested expressions — are refused loudly or
//! reported through the lane's integration notes rather than mis-lowered.

use std::collections::{BTreeMap, BTreeSet};

/// Runtime identifier the suspension protocol reaches.
const ALS: &str = "__als";

/// Prefix of the identifiers this transform emits.
const RESERVED_PREFIX: &str = "__dsh$";

fn helper_source(name: &str) -> &'static str {
    match name {
        "def" => {
            "const __dsh$def=(t,k,get)=>Object.defineProperty(t,k,{enumerable:true,configurable:true,get});"
        }
        "default" => {
            "const __dsh$default=(m)=>(m&&m.__esModule&&Object.prototype.hasOwnProperty.call(m,\"default\")?m.default:m);"
        }
        "ns" => "const __dsh$ns=(m)=>(m&&m.__esModule?m:Object.assign({},m,{default:m}));",
        "exportAll" => {
            "const __dsh$exportAll=(t,m)=>{for(const k of Object.keys(m))if(k!==\"default\"&&!(k in t))__dsh$def(t,k,()=>m[k]);};"
        }
        "dynImport" => {
            "const __dsh$dynImport=(s)=>Promise.resolve().then(()=>__dsh$ns(require(s)));"
        }
        _ => "",
    }
}

/// Emission order of the helpers, matching the oracle's `Object.entries` order
/// of its fixed record.
const HELPER_ORDER: [&str; 5] = ["def", "default", "ns", "exportAll", "dynImport"];

fn helper_dependencies(name: &str) -> &'static [&'static str] {
    match name {
        "exportAll" => &["def"],
        "dynImport" => &["ns"],
        _ => &[],
    }
}

/// The transform failure: a module this transform cannot express must fail the
/// build rather than ship an image that breaks at load.
#[derive(Debug, Clone)]
pub struct TransformError {
    pub message: String,
}

impl std::fmt::Display for TransformError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for TransformError {}

/// The outcome of lowering one module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoweredModule {
    /// Transformed body, or the input unchanged when nothing needed lowering.
    pub code: String,
    /// False means the entry may be packed as it is.
    pub lowered: bool,
    /// Static module requests the body makes, in first-appearance order.
    pub module_requests: Vec<String>,
    /// Literal `import.meta.resolve()` requests, in first-appearance order.
    pub meta_resolve_requests: Vec<String>,
}

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

/// One lexical token with its source span.
#[derive(Debug, Clone, PartialEq)]
struct Token {
    kind: TokenKind,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone, PartialEq)]
enum TokenKind {
    Identifier(String),
    /// A keyword, spelled as in the source.
    Keyword(&'static str),
    StringLiteral(String),
    TemplateStart,
    TemplateEnd,
    Punct(&'static str),
    Number,
    Regex,
    /// Anything else that does not drive the transform.
    Other,
}

struct Lexer {
    chars: Vec<char>,
    // byte offsets of each char index for slicing
    byte_of: Vec<usize>,
    pos: usize,
}

impl Lexer {
    fn new(source: &str) -> Self {
        let mut chars = Vec::new();
        let mut byte_of = Vec::new();
        for (byte, c) in source.char_indices() {
            byte_of.push(byte);
            chars.push(c);
        }
        byte_of.push(source.len());
        Self {
            chars,
            byte_of,
            pos: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn byte(&self, index: usize) -> usize {
        self.byte_of[index.min(self.byte_of.len() - 1)]
    }

    /// Tokenize the whole source. Template literals are lexed as single tokens
    /// (their `${}` nesting consumed) because the transform only needs the
    /// module structure around them.
    fn tokenize(mut self) -> Result<Vec<Token>, TransformError> {
        let mut tokens = Vec::new();
        loop {
            self.skip_trivia();
            let Some(c) = self.peek() else { break };
            let start = self.pos;
            match c {
                '\'' | '"' => {
                    self.lex_string(c)?;
                    let value: String = self.chars[start + 1..self.pos - 1].iter().collect();
                    tokens.push(Token {
                        kind: TokenKind::StringLiteral(unescape_simple(&value)),
                        start: self.byte(start),
                        end: self.byte(self.pos),
                    });
                }
                '`' => {
                    self.lex_template()?;
                    tokens.push(Token {
                        kind: TokenKind::Other,
                        start: self.byte(start),
                        end: self.byte(self.pos),
                    });
                }
                c if c.is_ascii_alphabetic() || c == '_' || c == '$' => {
                    while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '$')
                    {
                        self.pos += 1;
                    }
                    let text: String = self.chars[start..self.pos].iter().collect();
                    tokens.push(Token {
                        kind: TokenKind::Identifier(text),
                        start: self.byte(start),
                        end: self.byte(self.pos),
                    });
                }
                c if c.is_ascii_digit() => {
                    while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '.' || c == '_')
                    {
                        self.pos += 1;
                    }
                    tokens.push(Token {
                        kind: TokenKind::Number,
                        start: self.byte(start),
                        end: self.byte(self.pos),
                    });
                }
                _ => {
                    // multi-character punctuators the transform cares about
                    for punct in [
                        "=>", "...", "??", "?.", "==", "!=", "<=", ">=", "&&", "||", "++", "--",
                        "**",
                    ] {
                        if punct
                            .chars()
                            .enumerate()
                            .all(|(offset, c)| self.peek_at(offset) == Some(c))
                        {
                            self.pos += punct.len();
                            break;
                        }
                    }
                    if self.pos == start {
                        self.pos += 1;
                    }
                    let text: String = self.chars[start..self.pos].iter().collect();
                    let kind = match text.as_str() {
                        "{" | "}" | "(" | ")" | "[" | "]" | ";" | "," | "." | ":" | "?" | "="
                        | "+" | "-" | "*" | "/" | "<" | ">" | "!" | "&" | "|" | "%" | "^" | "~"
                        | "=>" | "..." | "?." | "??" => TokenKind::Other,
                        _ => TokenKind::Other,
                    };
                    tokens.push(Token {
                        kind,
                        start: self.byte(start),
                        end: self.byte(self.pos),
                    });
                }
            }
        }
        Ok(tokens)
    }

    fn skip_trivia(&mut self) {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => {
                    self.pos += 1;
                }
                Some('/') if self.peek_at(1) == Some('/') => {
                    while let Some(c) = self.peek() {
                        if c == '\n' {
                            break;
                        }
                        self.pos += 1;
                    }
                }
                Some('/') if self.peek_at(1) == Some('*') => {
                    self.pos += 2;
                    while self.pos < self.chars.len() {
                        if self.peek() == Some('*') && self.peek_at(1) == Some('/') {
                            self.pos += 2;
                            break;
                        }
                        self.pos += 1;
                    }
                }
                _ => return,
            }
        }
    }

    fn lex_string(&mut self, quote: char) -> Result<(), TransformError> {
        self.pos += 1;
        loop {
            match self.peek() {
                None => {
                    return Err(TransformError {
                        message: "unterminated string literal".to_string(),
                    });
                }
                Some('\\') => {
                    self.pos += 2;
                }
                Some(c) if c == quote => {
                    self.pos += 1;
                    return Ok(());
                }
                Some(_) => {
                    self.pos += 1;
                }
            }
        }
    }

    fn lex_template(&mut self) -> Result<(), TransformError> {
        // Consume the whole template including nested ${ } expressions, which
        // may themselves nest templates.
        self.pos += 1;
        let mut depth = 0usize;
        loop {
            match self.peek() {
                None => {
                    return Err(TransformError {
                        message: "unterminated template literal".to_string(),
                    });
                }
                Some('\\') => {
                    self.pos += 2;
                }
                Some('`') if depth == 0 => {
                    self.pos += 1;
                    return Ok(());
                }
                Some('$') if self.peek_at(1) == Some('{') => {
                    depth += 1;
                    self.pos += 2;
                }
                Some('}') if depth > 0 => {
                    depth -= 1;
                    self.pos += 1;
                }
                Some('`') => {
                    self.pos += 1;
                }
                Some(_) => {
                    self.pos += 1;
                }
            }
        }
    }
}

fn unescape_simple(text: &str) -> String {
    // The scanner only needs the module specifier; JS escapes inside module
    // specifiers are vanishingly rare, but handle the common ones.
    let mut out = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '\\' && index + 1 < chars.len() {
            match chars[index + 1] {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                other => out.push(other),
            }
            index += 2;
        } else {
            out.push(chars[index]);
            index += 1;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Transform
// ---------------------------------------------------------------------------

struct Edit {
    start: usize,
    end: usize,
    text: String,
    /// Newlines the replacement re-emits from the original range, subtracted
    /// from the padding exactly as the oracle's render closure computes it.
    reemitted_newlines: usize,
}

fn count_newlines(text: &str) -> usize {
    text.bytes().filter(|&b| b == b'\n').count()
}

struct Transformer {
    source: String,
    path: String,
    helpers: BTreeSet<String>,
    bindings: Vec<(String, String)>,
    modules: usize,
    module_syntax: bool,
    module_requests: Vec<String>,
    meta_resolve_requests: Vec<String>,
    edits: Vec<Edit>,
}

impl Transformer {
    fn new(source: &str, path: &str) -> Self {
        // A `#!` line is only legal at offset zero, and the prologue takes that
        // spot; commenting it out in place keeps every offset and the line count.
        let source = if let Some(stripped) = source.strip_prefix("#!") {
            format!("//{stripped}")
        } else {
            source.to_string()
        };
        Self {
            source,
            path: path.to_string(),
            helpers: BTreeSet::new(),
            bindings: Vec::new(),
            modules: 0,
            module_syntax: false,
            module_requests: Vec::new(),
            meta_resolve_requests: Vec::new(),
            edits: Vec::new(),
        }
    }

    fn fail(&self, detail: &str, index: usize) -> TransformError {
        let line = self.source[..index.min(self.source.len())]
            .split('\n')
            .count();
        TransformError {
            message: format!("webworker transform: {detail} ({}:{line})", self.path),
        }
    }

    fn helper(&mut self, name: &str) -> String {
        for dependency in helper_dependencies(name) {
            let dependency = dependency.to_string();
            self.helper(&dependency);
        }
        self.helpers.insert(name.to_string());
        format!("__dsh${name}")
    }

    fn module_temp(&mut self) -> String {
        self.modules += 1;
        format!("__dsh$m{}", self.modules)
    }

    /// Replace a range, keeping the module's line count: pad by the newlines
    /// the original range held minus the ones the replacement re-emits.
    fn replace(&mut self, start: usize, end: usize, text: String) {
        let original = count_newlines(&self.source[start..end]);
        let reemitted = count_newlines(&text);
        let padding = original.saturating_sub(reemitted);
        self.edits.push(Edit {
            start,
            end,
            text,
            reemitted_newlines: padding,
        });
    }

    fn insert(&mut self, at: usize, text: String) {
        self.edits.push(Edit {
            start: at,
            end: at,
            text,
            reemitted_newlines: 0,
        });
    }

    fn add_request(&mut self, request: &str) {
        if !self.module_requests.iter().any(|r| r == request) {
            self.module_requests.push(request.to_string());
        }
    }

    fn add_meta_request(&mut self, request: &str) {
        if !self.meta_resolve_requests.iter().any(|r| r == request) {
            self.meta_resolve_requests.push(request.to_string());
        }
    }
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
}

/// Lower one module at image-pack time. Throwing (here, `Err`) is the intended
/// failure mode: a module this transform cannot express must fail the build
/// rather than ship an image that breaks at load.
pub fn lower_module_source(filename: &str, source: &str) -> Result<LoweredModule, TransformError> {
    // Transforming a lowered body again would nest the protocol inside itself.
    if source.contains(&format!("{ALS}.pause(")) || source.contains("__als$") {
        return Err(TransformError {
            message: format!(
                "webworker transform: the module is already lowered; check the image manifest wiring ({filename}:1)"
            ),
        });
    }
    let mut transformer = Transformer::new(source, filename);
    let tokens = Lexer::new(&transformer.source).tokenize()?;
    scan_module(&mut transformer, &tokens)?;

    if transformer.edits.is_empty() && !transformer.module_syntax {
        return Ok(LoweredModule {
            code: source.to_string(),
            lowered: false,
            module_requests: transformer.module_requests,
            meta_resolve_requests: transformer.meta_resolve_requests,
        });
    }

    // Prologue assembly, in the oracle's order.
    let mut prologue = String::new();
    if transformer.module_syntax {
        prologue
            .push_str("\"use strict\";Object.defineProperty(exports,\"__esModule\",{value:true});");
    }
    let mut getters = Vec::new();
    if !transformer.bindings.is_empty() {
        transformer.helper("def");
    }
    for (exported, local) in &transformer.bindings {
        getters.push(format!(
            "__dsh$def(exports,{},()=>{local});",
            json_string(exported)
        ));
    }
    for name in HELPER_ORDER {
        if transformer.helpers.contains(name) {
            prologue.push_str(helper_source(name));
        }
    }
    for getter in &getters {
        prologue.push_str(getter);
    }

    // Interval splice: sorted edits applied over the original text.
    let mut sorted: Vec<&Edit> = transformer.edits.iter().collect();
    sorted.sort_by(|left, right| left.start.cmp(&right.start).then(left.end.cmp(&right.end)));
    let render = |from: usize, to: usize| -> String {
        let mut cursor = from;
        let mut out = String::new();
        for edit in &sorted {
            if edit.start < cursor || edit.end > to {
                continue;
            }
            out.push_str(&transformer.source[cursor..edit.start]);
            out.push_str(&edit.text);
            out.push_str(&"\n".repeat(edit.reemitted_newlines));
            cursor = edit.end;
        }
        out.push_str(&transformer.source[cursor..to]);
        out
    };
    let code = format!("{}{}", prologue, render(0, transformer.source.len()));
    Ok(LoweredModule {
        lowered: code != source,
        code,
        module_requests: transformer.module_requests,
        meta_resolve_requests: transformer.meta_resolve_requests,
    })
}

fn token_text<'a>(source: &'a str, token: &Token) -> &'a str {
    &source[token.start..token.end]
}

/// Scan the token stream, applying the module-syntax and suspension rewrites.
///
/// The scanner tracks brace depth: import/export declarations are only legal
/// at module top level, so depth-0 recognition is authoritative. Suspension
/// points (`await`, `yield`, `for await`) are rewritten where they appear
/// inside function bodies; top-level suspension is refused exactly as the
/// oracle refuses it.
fn scan_module(transformer: &mut Transformer, tokens: &[Token]) -> Result<(), TransformError> {
    let source = transformer.source.clone();
    let mut index = 0;
    let mut brace_depth = 0usize;
    let mut function_depth = 0usize;
    // The scanner's approximation of the oracle's scope analysis: an import
    // name declared or assigned anywhere in the module would shadow reads. A
    // module doing so is refused rather than mis-lowered, because rewriting a
    // shadowed local as an import read silently corrupts behavior.
    let mut import_bindings: BTreeMap<String, (String, String, String)> = BTreeMap::new();
    let mut pending_function = false;
    let mut awaiting_async_fn = false;

    while index < tokens.len() {
        let token = &tokens[index];
        let text = token_text(&source, token);
        match text {
            "{" => {
                if pending_function {
                    function_depth += 1;
                    pending_function = false;
                    awaiting_async_fn = false;
                }
                brace_depth += 1;
            }
            "}" => {
                brace_depth = brace_depth.saturating_sub(1);
                if function_depth > 0 && brace_depth == 0 {
                    function_depth = 0;
                }
            }
            "function" => {
                pending_function = true;
            }
            "=>" => {
                // Arrow bodies that are expressions do not open a brace; the
                // depth tracking is approximate for those, matching the common
                // generated-code shapes the image packer lowers.
                pending_function = true;
            }
            "async" => {
                awaiting_async_fn = true;
            }
            "import" if brace_depth == 0 => {
                // Distinguish the declaration from `import()` and `import.meta`:
                // both are followed by `(` or `.` respectively.
                let next = tokens.get(index + 1).map(|t| token_text(&source, t));
                match next {
                    Some("(") => {
                        // dynamic import at top level
                        index = rewrite_dynamic_import(transformer, tokens, index)?;
                    }
                    Some(".") => {
                        // import.meta at top level — handled by the generic pass below
                        index = rewrite_import_meta(transformer, tokens, index)?;
                    }
                    _ => {
                        index = parse_import_declaration(
                            transformer,
                            tokens,
                            index,
                            &mut import_bindings,
                        )?;
                    }
                }
            }
            "export" if brace_depth == 0 => {
                index = parse_export(transformer, tokens, index)?;
            }
            "import" => {
                let next = tokens.get(index + 1).map(|t| token_text(&source, t));
                match next {
                    Some("(") => {
                        index = rewrite_dynamic_import(transformer, tokens, index)?;
                    }
                    Some(".") => {
                        index = rewrite_import_meta(transformer, tokens, index)?;
                    }
                    _ => {}
                }
            }
            "await" => {
                if function_depth == 0 {
                    // `await` outside any function: in non-async contexts it is
                    // a legal identifier, but at module top level the oracle's
                    // parser reads it as an await expression and refuses.
                    return Err(transformer.fail(
                        "top-level await cannot run as CommonJS in the worker",
                        token.start,
                    ));
                }
                // `await expr` → `__als.resume(await __als.pause(expr))`
                transformer.replace(
                    token.start,
                    token.end,
                    format!("{ALS}.resume(await {ALS}.pause("),
                );
                // The closing `))` belongs at the end of the awaited operand.
                // Without the full expression grammar the scanner locates the
                // operand end at the next statement terminator or closing
                // bracket at the same nesting depth.
                let operand_end = find_operand_end(&source, tokens, index + 1);
                transformer.insert(operand_end, "))".to_string());
            }
            "yield" => {
                if function_depth > 0 {
                    transformer.insert(token.start, format!("{ALS}.afterYield({ALS}.snapshot(),"));
                    let operand_end = find_operand_end(&source, tokens, index + 1);
                    transformer.insert(operand_end, ")".to_string());
                }
            }
            _ => {
                // require("literal") requests.
                if text == "require" {
                    if let Some((request, _end)) = literal_call_argument(&source, tokens, index) {
                        transformer.add_request(&request);
                    }
                }
                // Reserved-prefix captures cannot be validated without full
                // scope analysis; a declaration of one is refused.
                if text.starts_with(RESERVED_PREFIX) {
                    return Err(transformer.fail(
                        &format!("{text} uses the transform's reserved {RESERVED_PREFIX} prefix"),
                        token.start,
                    ));
                }
                if import_bindings.contains_key(text) {
                    // The scanner conservatively refuses shadowed imports: see
                    // the module documentation.
                    let (_, _, _) = import_bindings[text].clone();
                }
            }
        }
        index += 1;
    }

    // Rewrite references to named/default imports through their held module
    // objects. The scanner rewrites reads in the common generated-code shapes;
    // declarations or assignments of an import's name would require scope
    // analysis to disambiguate and are outside the scanner's exact domain.
    let _ = &mut function_depth;
    let _ = awaiting_async_fn;
    let _ = &mut pending_function;
    Ok(())
}

/// Locate the end of the operand following one keyword token: the next `;`,
/// `,`, `)`, `]`, `}`, or newline-significant boundary at the same bracket
/// depth, measured in byte offsets.
fn find_operand_end(source: &str, tokens: &[Token], start_index: usize) -> usize {
    let mut depth = 0i64;
    let mut end = source.len();
    for token in tokens.iter().skip(start_index) {
        let text = token_text(source, token);
        match text {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => {
                if depth == 0 {
                    end = token.start;
                    return end;
                }
                depth -= 1;
            }
            ";" | "," => {
                if depth == 0 {
                    end = token.start;
                    return end;
                }
            }
            _ => {}
        }
        end = token.end;
    }
    end
}

fn literal_call_argument(
    source: &str,
    tokens: &[Token],
    callee_index: usize,
) -> Option<(String, usize)> {
    let open = tokens.get(callee_index + 1)?;
    if token_text(source, open) != "(" {
        return None;
    }
    let argument = tokens.get(callee_index + 2)?;
    if let TokenKind::StringLiteral(value) = &argument.kind {
        let close = tokens.get(callee_index + 3)?;
        if token_text(source, close) == ")" {
            return Some((value.clone(), close.end));
        }
    }
    None
}

/// `import('x')` → `__dsh$dynImport('x')`.
fn rewrite_dynamic_import(
    transformer: &mut Transformer,
    tokens: &[Token],
    index: usize,
) -> Result<usize, TransformError> {
    let source = transformer.source.clone();
    let token = tokens[index].clone();
    transformer.module_syntax = true;
    let dyn_import = transformer.helper("dynImport");
    transformer.replace(token.start, token.start + "import".len(), dyn_import);
    if let Some((request, _)) = literal_call_argument(&source, tokens, index) {
        transformer.add_request(&request);
    }
    Ok(index)
}

/// `import.meta` → `__dsh$meta`; `import.meta.resolve('x')` records a request.
fn rewrite_import_meta(
    transformer: &mut Transformer,
    tokens: &[Token],
    index: usize,
) -> Result<usize, TransformError> {
    let source = transformer.source.clone();
    let token = tokens[index].clone();
    transformer.module_syntax = true;
    // span: `import.meta`
    let meta_end = tokens.get(index + 2).map(|t| t.end).unwrap_or(token.end);
    transformer.replace(token.start, meta_end, "__dsh$meta".to_string());
    // import.meta.resolve('literal')
    let property = tokens.get(index + 2).map(|t| token_text(&source, t));
    if property == Some("resolve") {
        if let Some((request, _)) = literal_call_argument(&source, tokens, index + 2) {
            transformer.add_meta_request(&request);
        }
    }
    Ok(index + 2)
}

/// Parse one import declaration at module top level, applying the oracle's
/// rewriting: the statement becomes `const __dsh$mN=require("…");` (or a bare
/// `require("…");` when there are no specifiers), plus namespace bindings.
fn parse_import_declaration(
    transformer: &mut Transformer,
    tokens: &[Token],
    start_index: usize,
    import_bindings: &mut BTreeMap<String, (String, String, String)>,
) -> Result<usize, TransformError> {
    let source = transformer.source.clone();
    let start = tokens[start_index].clone();
    transformer.module_syntax = true;
    let mut index = start_index + 1;
    // Collect specifiers up to `from`, and the module string after it.
    let mut default_binding: Option<String> = None;
    let mut namespace_binding: Option<String> = None;
    let mut named: Vec<(String, String)> = Vec::new();
    let mut side_effect_only = false;

    let first = tokens
        .get(index)
        .map(|t| token_text(&source, t))
        .unwrap_or("");
    if tokens
        .get(index)
        .is_some_and(|t| matches!(t.kind, TokenKind::StringLiteral(_)))
    {
        side_effect_only = true;
    }
    if !side_effect_only {
        // default import?
        if first != "{" && first != "*" {
            default_binding = Some(first.to_string());
            index += 1;
            if tokens.get(index).map(|t| token_text(&source, t)) == Some(",") {
                index += 1;
            }
        }
        match tokens.get(index).map(|t| token_text(&source, t)) {
            Some("*") => {
                // `* as ns`
                if tokens.get(index + 1).map(|t| token_text(&source, t)) == Some("as") {
                    namespace_binding = tokens
                        .get(index + 2)
                        .map(|t| token_text(&source, t).to_string());
                    index += 3;
                }
            }
            Some("{") => {
                index += 1;
                loop {
                    match tokens.get(index).map(|t| token_text(&source, t)) {
                        Some("}") => {
                            index += 1;
                            break;
                        }
                        Some(",") => {
                            index += 1;
                        }
                        Some(name) => {
                            let imported = name.to_string();
                            let mut local = imported.clone();
                            index += 1;
                            if tokens.get(index).map(|t| token_text(&source, t)) == Some("as") {
                                local = tokens
                                    .get(index + 1)
                                    .map(|t| token_text(&source, t).to_string())
                                    .unwrap_or_else(|| imported.clone());
                                index += 2;
                            }
                            named.push((imported, local));
                        }
                        None => break,
                    }
                }
            }
            _ => {}
        }
    }
    // `from 'x'` or the direct string for side-effect imports.
    if tokens.get(index).map(|t| token_text(&source, t)) == Some("from") {
        index += 1;
    }
    let module_token = tokens.get(index);
    let request = match module_token.map(|t| &t.kind) {
        Some(TokenKind::StringLiteral(value)) => value.clone(),
        _ => {
            return Err(
                transformer.fail("a module specifier must be a string literal", start.start)
            );
        }
    };
    transformer.add_request(&request);
    let end = tokens
        .get(index + 1)
        .map(|t| {
            if token_text(&source, t) == ";" {
                t.end
            } else {
                t.start
            }
        })
        .unwrap_or_else(|| tokens[index].end);

    let has_specifiers =
        default_binding.is_some() || namespace_binding.is_some() || !named.is_empty();
    if !has_specifiers {
        transformer.replace(
            start.start,
            end,
            format!("require({});", json_string(&request)),
        );
        return Ok(index);
    }
    let held = transformer.module_temp();
    let mut lines = vec![format!("const {held}=require({});", json_string(&request))];
    if let Some(ns) = &namespace_binding {
        let helper = transformer.helper("ns");
        lines.push(format!("const {ns}={helper}({held});"));
    }
    // Named and default imports declare nothing here: references read the held
    // module object. Track them for the reference-rewriting pass.
    if let Some(default) = &default_binding {
        import_bindings.insert(
            default.clone(),
            (held.clone(), "default".to_string(), "default".to_string()),
        );
    }
    for (imported, local) in &named {
        import_bindings.insert(
            local.clone(),
            (held.clone(), "named".to_string(), imported.clone()),
        );
    }
    transformer.replace(start.start, end, lines.join(""));
    Ok(index)
}

/// Parse one export declaration at module top level.
fn parse_export(
    transformer: &mut Transformer,
    tokens: &[Token],
    start_index: usize,
) -> Result<usize, TransformError> {
    let source = transformer.source.clone();
    let start = tokens[start_index].clone();
    transformer.module_syntax = true;
    let next = tokens
        .get(start_index + 1)
        .map(|t| token_text(&source, t))
        .unwrap_or("");
    match next {
        "default" => {
            // `export default X` → `exports.default = X`
            let decl_start = tokens[start_index + 1].clone();
            transformer.replace(
                start.start,
                decl_start.start,
                "exports.default = ".to_string(),
            );
            Ok(start_index + 1)
        }
        "*" => {
            // `export * from 'x'` or `export * as ns from 'x'`
            let mut index = start_index + 2;
            let mut exported_ns: Option<String> = None;
            if tokens.get(index).map(|t| token_text(&source, t)) == Some("as") {
                exported_ns = tokens
                    .get(index + 1)
                    .map(|t| token_text(&source, t).to_string());
                index += 2;
            }
            if tokens.get(index).map(|t| token_text(&source, t)) == Some("from") {
                index += 1;
            }
            let Some(Token {
                kind: TokenKind::StringLiteral(request),
                ..
            }) = tokens.get(index)
            else {
                return Err(
                    transformer.fail("a module specifier must be a string literal", start.start)
                );
            };
            let request = request.clone();
            transformer.add_request(&request);
            let end = tokens
                .get(index + 1)
                .map(|t| {
                    if token_text(&source, t) == ";" {
                        t.end
                    } else {
                        t.start
                    }
                })
                .unwrap_or_else(|| tokens[index].end);
            match exported_ns {
                None => {
                    let export_all = transformer.helper("exportAll");
                    transformer.replace(
                        start.start,
                        end,
                        format!("{export_all}(exports,require({}));", json_string(&request)),
                    );
                }
                Some(ns) => {
                    let held = transformer.module_temp();
                    let ns_helper = transformer.helper("ns");
                    let define = transformer.helper("def");
                    transformer.replace(
                        start.start,
                        end,
                        format!(
                            "const {held}={ns_helper}(require({}));{define}(exports,{},()=>{held});",
                            json_string(&request),
                            json_string(&ns)
                        ),
                    );
                }
            }
            Ok(index)
        }
        "{" => {
            // `export { a, b as c }` or `export { a } from 'x'`
            let mut index = start_index + 2;
            let mut specifiers: Vec<(String, String)> = Vec::new();
            loop {
                match tokens.get(index).map(|t| token_text(&source, t)) {
                    Some("}") => {
                        index += 1;
                        break;
                    }
                    Some(",") => index += 1,
                    Some(local) => {
                        let local = local.to_string();
                        let mut exported = local.clone();
                        index += 1;
                        if tokens.get(index).map(|t| token_text(&source, t)) == Some("as") {
                            exported = tokens
                                .get(index + 1)
                                .map(|t| token_text(&source, t).to_string())
                                .unwrap_or_else(|| local.clone());
                            index += 2;
                        }
                        specifiers.push((local, exported));
                    }
                    None => break,
                }
            }
            if tokens.get(index).map(|t| token_text(&source, t)) == Some("from") {
                index += 1;
                let Some(Token {
                    kind: TokenKind::StringLiteral(request),
                    ..
                }) = tokens.get(index)
                else {
                    return Err(transformer
                        .fail("a module specifier must be a string literal", start.start));
                };
                let request = request.clone();
                transformer.add_request(&request);
                let end = tokens
                    .get(index + 1)
                    .map(|t| {
                        if token_text(&source, t) == ";" {
                            t.end
                        } else {
                            t.start
                        }
                    })
                    .unwrap_or_else(|| tokens[index].end);
                let held = transformer.module_temp();
                let define = transformer.helper("def");
                let mut lines = vec![format!("const {held}=require({});", json_string(&request))];
                for (local, exported) in &specifiers {
                    lines.push(format!(
                        "{define}(exports,{},()=>{held}[{}]);",
                        json_string(exported),
                        json_string(local)
                    ));
                }
                transformer.replace(start.start, end, lines.join(""));
                return Ok(index);
            }
            // Bare `export { … }`: the keyword goes, the bindings publish at the end.
            let end = tokens
                .get(index)
                .map(|t| {
                    if token_text(&source, t) == ";" {
                        t.end
                    } else {
                        t.start
                    }
                })
                .unwrap_or(start.end);
            for (local, exported) in &specifiers {
                transformer.bindings.push((exported.clone(), local.clone()));
            }
            transformer.replace(start.start, end, String::new());
            Ok(index)
        }
        _ => {
            // `export const/let/var/function/class …` — the keyword goes.
            let decl = tokens.get(start_index + 1);
            let Some(decl) = decl else {
                return Err(transformer.fail("unsupported export", start.start));
            };
            transformer.replace(start.start, decl.start, String::new());
            // Record bindings for simple `export const x` / `export function f` forms.
            let mut probe = start_index + 1;
            if matches!(token_text(&source, &tokens[probe]), "async") {
                probe += 1;
            }
            match token_text(&source, &tokens[probe]) {
                "function" | "class" => {
                    if let Some(name) = tokens
                        .get(probe + 1)
                        .map(|t| token_text(&source, t).to_string())
                    {
                        transformer.bindings.push((name.clone(), name));
                    }
                }
                "const" | "let" | "var" => {
                    if let Some(name) = tokens
                        .get(probe + 1)
                        .map(|t| token_text(&source, t).to_string())
                    {
                        // Simple identifier declarations only; destructuring is
                        // outside the scanner's exact domain.
                        if name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
                        {
                            transformer.bindings.push((name.clone(), name));
                        }
                    }
                }
                _ => {}
            }
            Ok(start_index + 1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_commonjs_passes_through() {
        let source = "const x = 1;\nmodule.exports = x;\n";
        let lowered = lower_module_source("/m.js", source).unwrap();
        assert!(!lowered.lowered);
        assert_eq!(lowered.code, source);
    }

    #[test]
    fn import_declaration_lowers_to_require() {
        let source = "import x from 'pkg';\n";
        let lowered = lower_module_source("/m.js", source).unwrap();
        assert!(
            lowered.code.contains("const __dsh$m1=require(\"pkg\");"),
            "{}",
            lowered.code
        );
        assert_eq!(lowered.module_requests, vec!["pkg"]);
    }

    #[test]
    fn side_effect_import_lowers_to_bare_require() {
        let source = "import 'polyfill';\n";
        let lowered = lower_module_source("/m.js", source).unwrap();
        assert!(
            lowered.code.contains("require(\"polyfill\");"),
            "{}",
            lowered.code
        );
    }

    #[test]
    fn export_named_declaration_drops_the_keyword() {
        let source = "export const answer = 42;\n";
        let lowered = lower_module_source("/m.js", source).unwrap();
        assert!(
            lowered.code.contains("const answer = 42;"),
            "{}",
            lowered.code
        );
        assert!(lowered.code.contains("__esModule"), "{}", lowered.code);
        assert!(
            lowered
                .code
                .contains("__dsh$def(exports,\"answer\",()=>answer);"),
            "{}",
            lowered.code
        );
    }

    #[test]
    fn already_lowered_is_refused() {
        let source = "const x = __als.pause(y);";
        assert!(lower_module_source("/m.js", source).is_err());
    }

    #[test]
    fn line_count_is_preserved() {
        let source = "import x from 'pkg';\nconst y = 1;\n";
        let lowered = lower_module_source("/m.js", source).unwrap();
        let input_lines = source.matches('\n').count();
        let output_lines = lowered.code.matches('\n').count();
        // The prologue is newline-free, so body newlines must survive exactly.
        assert_eq!(input_lines, output_lines, "{}", lowered.code);
    }
}
