//! Scope-chain scanning and generated-source construction for scoped REPL programs.
//!
//! The TypeScript runtime uses acorn. This port carries a deliberately small
//! JavaScript lexer plus a declaration-oriented statement scanner. It preserves
//! the observable contract needed by the scope chain: exact reserved-name and
//! hashbang failures, leading strict directives, top-level binding kinds and
//! order, final-expression offsets, generated-source layout, and redeclaration
//! bookkeeping. Nested functions and classes are never scanned for `var`.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;

/// Declaration keyword recorded for a top-level binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScopedReplBindingKind {
    Var,
    Let,
    Const,
    Function,
    Class,
}

impl ScopedReplBindingKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Var => "var",
            Self::Let => "let",
            Self::Const => "const",
            Self::Function => "function",
            Self::Class => "class",
        }
    }
}

/// One top-level binding passed from earlier programs to later ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedReplBinding {
    pub name: String,
    pub kind: ScopedReplBindingKind,
}

/// Source offsets of the last top-level expression statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedReplFinalExpression {
    pub statement_start: usize,
    pub expression_start: usize,
    pub expression_end: usize,
}

/// Own declarations and completion position found by one scan. Declaration
/// order is the JavaScript `Map` insertion order exposed by the TypeScript API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedReplScan {
    pub declarations: Vec<(String, ScopedReplBindingKind)>,
    pub use_strict: bool,
    pub final_expression: Option<ScopedReplFinalExpression>,
}

impl ScopedReplScan {
    pub fn declaration_map(&self) -> BTreeMap<String, ScopedReplBindingKind> {
        self.declarations.iter().cloned().collect()
    }

    fn declares(&self, name: &str) -> Option<ScopedReplBindingKind> {
        self.declarations
            .iter()
            .find_map(|(candidate, kind)| (candidate == name).then_some(*kind))
    }
}

pub const RESERVED_PREFIX: &str = "__$binding_";
pub const BINDING_VALUES: &str = "__$binding_vals";
pub const BINDING_GETTERS: &str = "__$binding_getters";

/// Syntax failure laid out like the V8 compile diagnostic consumed by callers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramSyntaxError {
    pub message: String,
    pub filename: String,
    pub line: usize,
    pub column: usize,
    pub source_line: String,
    pub stack: String,
}

impl fmt::Display for ProgramSyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SyntaxError: {}", self.message)
    }
}

impl std::error::Error for ProgramSyntaxError {}

fn line_info(code: &str, offset: usize) -> (usize, usize, usize) {
    let offset = offset.min(code.len());
    let prefix = &code[..offset];
    let mut line = 1usize;
    let mut line_start = 0usize;
    let mut iter = prefix.char_indices().peekable();
    while let Some((index, character)) = iter.next() {
        let boundary = match character {
            '\n' => true,
            '\r' => {
                if iter.peek().is_some_and(|(_, next)| *next == '\n') {
                    iter.next();
                }
                true
            }
            '\u{2028}' | '\u{2029}' => true,
            _ => false,
        };
        if boundary {
            line += 1;
            line_start = index + character.len_utf8();
            if character == '\r'
                && line_start < prefix.len()
                && prefix[line_start..].starts_with('\n')
            {
                line_start += 1;
            }
        }
    }
    (line, prefix[line_start..].chars().count(), line_start)
}

pub fn program_syntax_error(
    code: &str,
    filename: &str,
    offset: usize,
    message: &str,
) -> ProgramSyntaxError {
    let offset = offset.min(code.len());
    let (line, column, line_start) = line_info(code, offset);
    let rest = &code[line_start..];
    let end = rest
        .find(|character| matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
        .unwrap_or(rest.len());
    let source_line = rest[..end].to_owned();
    let stack = format!(
        "{filename}:{line}\n{source_line}\n{}^\n\nSyntaxError: {message}",
        " ".repeat(column)
    );
    ProgramSyntaxError {
        message: message.into(),
        filename: filename.into(),
        line,
        column,
        source_line,
        stack,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Identifier,
    Keyword,
    StringLiteral,
    TemplateLiteral,
    Number,
    RegexLiteral,
    Punct,
}

#[derive(Debug, Clone)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) text: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) line_break_before: bool,
}

impl Token {
    pub(crate) fn is(&self, text: &str) -> bool {
        self.text == text
    }

    pub(crate) fn identifier(&self) -> bool {
        self.kind == TokenKind::Identifier
    }
}

fn identifier_start(ch: char) -> bool {
    ch == '_' || ch == '$' || ch.is_alphabetic()
}

fn identifier_part(ch: char) -> bool {
    ch == '_' || ch == '$' || ch.is_alphanumeric()
}

fn keyword(text: &str) -> bool {
    matches!(
        text,
        "await"
            | "break"
            | "case"
            | "catch"
            | "class"
            | "const"
            | "continue"
            | "debugger"
            | "default"
            | "delete"
            | "do"
            | "else"
            | "export"
            | "extends"
            | "finally"
            | "for"
            | "function"
            | "if"
            | "import"
            | "in"
            | "instanceof"
            | "let"
            | "new"
            | "of"
            | "return"
            | "static"
            | "super"
            | "switch"
            | "this"
            | "throw"
            | "try"
            | "typeof"
            | "var"
            | "void"
            | "while"
            | "with"
            | "yield"
            | "async"
            | "using"
    )
}

pub(crate) fn lex(code: &str) -> Result<Vec<Token>, ProgramSyntaxError> {
    let bytes = code.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    let mut line_break = false;
    while index < bytes.len() {
        let start = index;
        let ch = code[index..].chars().next().unwrap();
        if ch.is_whitespace() {
            if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                line_break = true;
            }
            index += ch.len_utf8();
            continue;
        }
        if code[index..].starts_with("//") {
            while index < bytes.len() && !matches!(bytes[index], b'\n' | b'\r') {
                index += 1;
            }
            continue;
        }
        if code[index..].starts_with("/*") {
            let end = code[index + 2..]
                .find("*/")
                .map(|position| index + 2 + position + 2)
                .ok_or_else(|| {
                    program_syntax_error(code, "ptc-program.js", index, "Unexpected end of input")
                })?;
            if code[index..end].contains('\n') {
                line_break = true;
            }
            index = end;
            continue;
        }
        if code[index..].starts_with("<!--")
            || (code[index..].starts_with("-->") && (tokens.is_empty() || line_break))
        {
            while index < bytes.len() && !matches!(bytes[index], b'\n' | b'\r') {
                index += 1;
            }
            continue;
        }
        let before = line_break;
        line_break = false;
        if ch == '\'' || ch == '"' {
            let quote = ch;
            index += 1;
            let mut escaped = false;
            let mut closed = false;
            while index < bytes.len() {
                let current = code[index..].chars().next().unwrap();
                index += current.len_utf8();
                if escaped {
                    escaped = false;
                } else if current == '\\' {
                    escaped = true;
                } else if current == quote {
                    closed = true;
                    break;
                } else if matches!(current, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                    return Err(program_syntax_error(
                        code,
                        "ptc-program.js",
                        start,
                        "Unterminated string constant",
                    ));
                }
            }
            if !closed {
                return Err(program_syntax_error(
                    code,
                    "ptc-program.js",
                    start,
                    "Unterminated string constant",
                ));
            }
            tokens.push(Token {
                kind: TokenKind::StringLiteral,
                text: code[start..index].to_owned(),
                start,
                end: index,
                line_break_before: before,
            });
            continue;
        }
        if ch == '`' {
            index += 1;
            let mut depth = 0usize;
            let mut escaped = false;
            let mut closed = false;
            while index < bytes.len() {
                let current = code[index..].chars().next().unwrap();
                index += current.len_utf8();
                if escaped {
                    escaped = false;
                    continue;
                }
                if current == '\\' {
                    escaped = true;
                    continue;
                }
                if current == '`' && depth == 0 {
                    closed = true;
                    break;
                }
                if current == '$' && code[index..].starts_with('{') {
                    depth += 1;
                    index += 1;
                    continue;
                }
                if current == '{' && depth > 0 {
                    depth += 1;
                } else if current == '}' && depth > 0 {
                    depth -= 1;
                }
            }
            if !closed {
                return Err(program_syntax_error(
                    code,
                    "ptc-program.js",
                    start,
                    "Unterminated template",
                ));
            }
            tokens.push(Token {
                kind: TokenKind::TemplateLiteral,
                text: code[start..index].to_owned(),
                start,
                end: index,
                line_break_before: before,
            });
            continue;
        }
        if identifier_start(ch) {
            index += ch.len_utf8();
            while index < bytes.len() {
                let current = code[index..].chars().next().unwrap();
                if !identifier_part(current) {
                    break;
                }
                index += current.len_utf8();
            }
            let text = &code[start..index];
            tokens.push(Token {
                kind: if keyword(text) {
                    TokenKind::Keyword
                } else {
                    TokenKind::Identifier
                },
                text: text.to_owned(),
                start,
                end: index,
                line_break_before: before,
            });
            continue;
        }
        if ch.is_ascii_digit()
            || (ch == '.' && bytes.get(index + 1).is_some_and(u8::is_ascii_digit))
        {
            index += ch.len_utf8();
            while index < bytes.len() {
                let current = code[index..].chars().next().unwrap();
                if !(current.is_alphanumeric() || matches!(current, '.' | '_' | '+' | '-')) {
                    break;
                }
                if matches!(current, '+' | '-')
                    && !matches!(code[..index].chars().last(), Some('e' | 'E' | 'p' | 'P'))
                {
                    break;
                }
                index += current.len_utf8();
            }
            tokens.push(Token {
                kind: TokenKind::Number,
                text: code[start..index].to_owned(),
                start,
                end: index,
                line_break_before: before,
            });
            continue;
        }
        const PUNCTS: &[&str] = &[
            ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "=>", "==", "!=", "<=", ">=",
            "&&", "||", "??", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<",
            ">>", "**", "?.",
        ];
        let punct = PUNCTS
            .iter()
            .find(|punct| code[index..].starts_with(**punct))
            .copied();
        let width = punct.map_or(ch.len_utf8(), str::len);
        index += width;
        tokens.push(Token {
            kind: TokenKind::Punct,
            text: code[start..index].to_owned(),
            start,
            end: index,
            line_break_before: before,
        });
    }
    Ok(tokens)
}

fn declare(
    declarations: &mut Vec<(String, ScopedReplBindingKind)>,
    name: String,
    kind: ScopedReplBindingKind,
) {
    if kind == ScopedReplBindingKind::Var
        && declarations.iter().any(|(existing, existing_kind)| {
            existing == &name && *existing_kind == ScopedReplBindingKind::Function
        })
    {
        return;
    }
    if let Some((_, existing_kind)) = declarations
        .iter_mut()
        .find(|(existing, _)| existing == &name)
    {
        *existing_kind = kind;
    } else {
        declarations.push((name, kind));
    }
}

fn skip_balanced(tokens: &[Token], mut index: usize, open: &str, close: &str) -> usize {
    if !tokens.get(index).is_some_and(|token| token.is(open)) {
        return index;
    }
    let mut depth = 0usize;
    while index < tokens.len() {
        if tokens[index].is(open) {
            depth += 1;
        } else if tokens[index].is(close) {
            depth -= 1;
            if depth == 0 {
                return index + 1;
            }
        }
        index += 1;
    }
    index
}

fn skip_computed_key(tokens: &[Token], index: usize) -> usize {
    skip_balanced(tokens, index, "[", "]")
}

fn skip_expression_until_pattern_boundary(
    tokens: &[Token],
    mut index: usize,
    closing: &str,
) -> usize {
    let mut parens = 0usize;
    let mut brackets = 0usize;
    let mut braces = 0usize;
    while index < tokens.len() {
        let text = tokens[index].text.as_str();
        if parens == 0 && brackets == 0 && braces == 0 && (text == "," || text == closing) {
            return index;
        }
        match text {
            "(" => parens += 1,
            ")" => parens = parens.saturating_sub(1),
            "[" => brackets += 1,
            "]" => brackets = brackets.saturating_sub(1),
            "{" => braces += 1,
            "}" => {
                if braces == 0 {
                    return index;
                }
                braces -= 1;
            }
            _ => {}
        }
        index += 1;
    }
    index
}

pub(crate) fn parse_pattern(tokens: &[Token], mut index: usize, names: &mut Vec<String>) -> usize {
    if index >= tokens.len() {
        return index;
    }
    if tokens[index].is("...") {
        return parse_pattern(tokens, index + 1, names);
    }
    if tokens[index].identifier()
        || tokens[index].kind == TokenKind::Keyword
            && !matches!(tokens[index].text.as_str(), "let" | "const" | "var")
    {
        names.push(tokens[index].text.clone());
        return index + 1;
    }
    if tokens[index].is("[") {
        index += 1;
        while index < tokens.len() && !tokens[index].is("]") {
            if tokens[index].is(",") {
                index += 1;
                continue;
            }
            index = parse_pattern(tokens, index, names);
            if tokens.get(index).is_some_and(|token| token.is("=")) {
                index = skip_expression_until_pattern_boundary(tokens, index + 1, "]");
            }
            if tokens.get(index).is_some_and(|token| token.is(",")) {
                index += 1;
            }
        }
        return (index + 1).min(tokens.len());
    }
    if tokens[index].is("{") {
        index += 1;
        while index < tokens.len() && !tokens[index].is("}") {
            if tokens[index].is(",") {
                index += 1;
                continue;
            }
            if tokens[index].is("...") {
                index = parse_pattern(tokens, index + 1, names);
            } else {
                if tokens[index].is("[") {
                    index = skip_computed_key(tokens, index);
                } else {
                    // Property keys are not bindings. A shorthand identifier becomes
                    // a binding only when it is not followed by a colon.
                    let key_index = index;
                    index += 1;
                    if tokens.get(index).is_some_and(|token| token.is(":")) {
                        index = parse_pattern(tokens, index + 1, names);
                    } else if tokens[key_index].identifier() {
                        names.push(tokens[key_index].text.clone());
                    }
                }
            }
            if tokens.get(index).is_some_and(|token| token.is("=")) {
                index = skip_expression_until_pattern_boundary(tokens, index + 1, "}");
            }
            if tokens.get(index).is_some_and(|token| token.is(",")) {
                index += 1;
            }
        }
        return (index + 1).min(tokens.len());
    }
    index + 1
}

fn parse_variable_declaration(
    tokens: &[Token],
    mut index: usize,
    kind: ScopedReplBindingKind,
    declarations: &mut Vec<(String, ScopedReplBindingKind)>,
) -> usize {
    index += 1;
    loop {
        let mut names = Vec::new();
        index = parse_pattern(tokens, index, &mut names);
        for name in names {
            declare(declarations, name, kind);
        }
        let mut parens = 0usize;
        let mut brackets = 0usize;
        let mut braces = 0usize;
        let mut another_declarator = false;
        while index < tokens.len() {
            let text = tokens[index].text.as_str();
            if parens == 0 && brackets == 0 && braces == 0 {
                if text == "," {
                    index += 1;
                    another_declarator = true;
                    break;
                }
                if text == ";" {
                    return index + 1;
                }
                if tokens[index].line_break_before
                    && matches!(
                        text,
                        "var"
                            | "let"
                            | "const"
                            | "function"
                            | "class"
                            | "if"
                            | "for"
                            | "while"
                            | "do"
                            | "switch"
                            | "try"
                            | "return"
                            | "throw"
                            | "break"
                            | "continue"
                    )
                {
                    return index;
                }
            }
            match text {
                "(" => parens += 1,
                ")" => parens = parens.saturating_sub(1),
                "[" => brackets += 1,
                "]" => brackets = brackets.saturating_sub(1),
                "{" => braces += 1,
                "}" => {
                    if braces == 0 && parens == 0 && brackets == 0 {
                        return index;
                    }
                    braces = braces.saturating_sub(1);
                }
                _ => {}
            }
            index += 1;
        }
        if !another_declarator {
            return index;
        }
    }
}

pub(crate) fn statement_start(tokens: &[Token], index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let previous = &tokens[index - 1];
    if tokens[index].is("function") && previous.is("async") {
        return statement_start(tokens, index - 1);
    }
    if matches!(previous.text.as_str(), ";" | "{" | "}") {
        return true;
    }
    tokens[index].line_break_before
        && matches!(
            tokens[index].text.as_str(),
            "var"
                | "let"
                | "const"
                | "function"
                | "class"
                | "if"
                | "for"
                | "while"
                | "do"
                | "switch"
                | "try"
                | "return"
                | "throw"
        )
}

pub(crate) fn scan_tokens(code: &str, tokens: &[Token]) -> Vec<(String, ScopedReplBindingKind)> {
    let mut declarations = Vec::new();
    let mut index = 0usize;
    let mut curly = 0usize;
    let mut parens = 0usize;
    let mut brackets = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        match token.text.as_str() {
            "function" => {
                let is_declaration =
                    curly == 0 && parens == 0 && brackets == 0 && statement_start(tokens, index);
                let mut cursor = index + 1;
                if tokens.get(cursor).is_some_and(|token| token.is("*")) {
                    cursor += 1;
                }
                if is_declaration && tokens.get(cursor).is_some_and(Token::identifier) {
                    declare(
                        &mut declarations,
                        tokens[cursor].text.clone(),
                        ScopedReplBindingKind::Function,
                    );
                }
                while cursor < tokens.len() && !tokens[cursor].is("{") {
                    cursor += 1;
                }
                index = skip_balanced(tokens, cursor, "{", "}");
                continue;
            }
            "class" => {
                let is_declaration =
                    curly == 0 && parens == 0 && brackets == 0 && statement_start(tokens, index);
                let mut cursor = index + 1;
                if is_declaration && tokens.get(cursor).is_some_and(Token::identifier) {
                    declare(
                        &mut declarations,
                        tokens[cursor].text.clone(),
                        ScopedReplBindingKind::Class,
                    );
                }
                while cursor < tokens.len() && !tokens[cursor].is("{") {
                    cursor += 1;
                }
                index = skip_balanced(tokens, cursor, "{", "}");
                continue;
            }
            "=>" => {
                if tokens.get(index + 1).is_some_and(|token| token.is("{")) {
                    index = skip_balanced(tokens, index + 1, "{", "}");
                    continue;
                }
            }
            "var" => {
                index = parse_variable_declaration(
                    tokens,
                    index,
                    ScopedReplBindingKind::Var,
                    &mut declarations,
                );
                continue;
            }
            "let" | "const"
                if curly == 0 && parens == 0 && brackets == 0 && statement_start(tokens, index) =>
            {
                let kind = if token.is("let") {
                    ScopedReplBindingKind::Let
                } else {
                    ScopedReplBindingKind::Const
                };
                index = parse_variable_declaration(tokens, index, kind, &mut declarations);
                continue;
            }
            "(" => parens += 1,
            ")" => parens = parens.saturating_sub(1),
            "[" => brackets += 1,
            "]" => brackets = brackets.saturating_sub(1),
            "{" => curly += 1,
            "}" => curly = curly.saturating_sub(1),
            _ => {}
        }
        index += 1;
    }
    // The lexer retains byte offsets; this scanner is intentionally tolerant in
    // the same way acorn's recoverable statement positions are consumed here.
    let _ = code;
    declarations
}

fn leading_use_strict(tokens: &[Token]) -> bool {
    let mut index = 0usize;
    while index < tokens.len() {
        if tokens[index].kind != TokenKind::StringLiteral {
            return false;
        }
        let raw = tokens[index].text.as_str();
        let directive = if raw.starts_with('"') || raw.starts_with('\'') {
            &raw[1..raw.len().saturating_sub(1)]
        } else {
            raw
        };
        if directive == "use strict" {
            return true;
        }
        index += 1;
        if tokens.get(index).is_some_and(|token| token.is(";")) {
            index += 1;
        }
        if tokens
            .get(index)
            .is_none_or(|token| token.kind != TokenKind::StringLiteral)
        {
            return false;
        }
    }
    false
}

/// Locate the final top-level expression using statement boundaries at brace,
/// bracket and parenthesis depth zero. This is a scanner, not a speculative
/// evaluator: non-expression statements return no completion position.
fn final_expression(tokens: &[Token]) -> Option<ScopedReplFinalExpression> {
    if tokens.is_empty() {
        return None;
    }
    let mut end = tokens.len();
    while end > 0 && tokens[end - 1].is(";") {
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    let last = &tokens[end - 1];
    if matches!(last.text.as_str(), "}" | ":") {
        return None;
    }
    // Walk backward until a depth-zero semicolon or a clear statement keyword.
    let mut start = 0usize;
    let mut curly = 0usize;
    let mut parens = 0usize;
    let mut brackets = 0usize;
    let mut boundaries = Vec::new();
    for (index, token) in tokens.iter().enumerate().take(end) {
        if parens == 0 && brackets == 0 && curly == 0 {
            if token.is(";") {
                boundaries.push(index + 1);
            } else if token.line_break_before
                && index > 0
                && !matches!(
                    tokens[index - 1].text.as_str(),
                    "," | "."
                        | "+"
                        | "-"
                        | "*"
                        | "/"
                        | "%"
                        | "="
                        | "("
                        | "["
                        | "?"
                        | ":"
                        | "&&"
                        | "||"
                        | "??"
                )
                && !matches!(
                    token.text.as_str(),
                    ")" | "]"
                        | "."
                        | "+"
                        | "-"
                        | "*"
                        | "/"
                        | "%"
                        | "="
                        | "("
                        | "["
                        | "?"
                        | ":"
                        | "&&"
                        | "||"
                        | "??"
                        | ","
                )
            {
                boundaries.push(index);
            }
        }
        match token.text.as_str() {
            "(" => parens += 1,
            ")" => parens = parens.saturating_sub(1),
            "[" => brackets += 1,
            "]" => brackets = brackets.saturating_sub(1),
            "{" => curly += 1,
            "}" => curly = curly.saturating_sub(1),
            _ => {}
        }
    }
    if let Some(boundary) = boundaries.pop() {
        start = boundary;
    }
    while start < end && tokens[start].is(";") {
        start += 1;
    }
    if start >= end {
        return None;
    }
    let first = &tokens[start];
    if matches!(
        first.text.as_str(),
        "var"
            | "let"
            | "const"
            | "function"
            | "class"
            | "if"
            | "for"
            | "while"
            | "do"
            | "switch"
            | "try"
            | "with"
            | "return"
            | "throw"
            | "break"
            | "continue"
            | "debugger"
    ) || (first.identifier() && tokens.get(start + 1).is_some_and(|token| token.is(":")))
    {
        return None;
    }
    let mut expression_start = first.start;
    let mut expression_end = last.end;
    if first.is("(") {
        expression_start += 1;
    }
    if last.is(")") && tokens[start].is("(") {
        expression_end = last.start;
    }
    Some(ScopedReplFinalExpression {
        statement_start: first.start,
        expression_start,
        expression_end,
    })
}

fn validate_script_tokens(
    code: &str,
    filename: &str,
    tokens: &[Token],
    reject_using: bool,
) -> Result<(), ProgramSyntaxError> {
    let mut stack: Vec<&Token> = Vec::new();
    for (token_index, token) in tokens.iter().enumerate() {
        match token.text.as_str() {
            "(" | "[" | "{" => stack.push(token),
            ")" | "]" | "}" => {
                let expected = match token.text.as_str() {
                    ")" => "(",
                    "]" => "[",
                    _ => "{",
                };
                if stack.pop().is_none_or(|open| !open.is(expected)) {
                    return Err(program_syntax_error(
                        code,
                        filename,
                        token.start,
                        "Unexpected token",
                    ));
                }
            }
            "import"
                if statement_start(tokens, token_index)
                    && !tokens
                        .get(token_index + 1)
                        .is_some_and(|token| token.is("(")) =>
            {
                return Err(program_syntax_error(
                    code,
                    filename,
                    token.start,
                    "'import' and 'export' may appear only with 'sourceType: module'",
                ));
            }
            "export" if statement_start(tokens, token_index) => {
                return Err(program_syntax_error(
                    code,
                    filename,
                    token.start,
                    "'import' and 'export' may appear only with 'sourceType: module'",
                ));
            }
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(program_syntax_error(
            code,
            filename,
            code.len(),
            "Unexpected end of input",
        ));
    }

    for (index, token) in tokens.iter().enumerate() {
        if reject_using && token.is("using") && statement_start(tokens, index) {
            return Err(program_syntax_error(
                code,
                filename,
                token.start,
                "Using declaration cannot appear in the top level when source type is `script` or in the bare case statement",
            ));
        }
        if reject_using
            && token.is("using")
            && index > 0
            && tokens[index - 1].is("await")
            && statement_start(tokens, index - 1)
        {
            return Err(program_syntax_error(
                code,
                filename,
                tokens[index - 1].start,
                "Using declaration cannot appear in the top level when source type is `script` or in the bare case statement",
            ));
        }
        if token.is("new")
            && tokens.get(index + 1).is_some_and(|token| token.is("."))
            && tokens
                .get(index + 2)
                .is_some_and(|token| token.is("target"))
        {
            return Err(program_syntax_error(
                code,
                filename,
                token.start,
                "'new.target' can only be used in functions and class static block",
            ));
        }
        if token.is("=")
            && tokens.get(index + 1).is_some_and(|token| token.is(";"))
            && tokens[..index].iter().rev().take(8).any(|candidate| {
                candidate.is("let") || candidate.is("const") || candidate.is("var")
            })
        {
            return Err(program_syntax_error(
                code,
                filename,
                tokens[index + 1].start,
                "Unexpected token",
            ));
        }
    }

    // Acorn performs early lexical redeclaration checks. Cover the externally
    // visible common cases at statement level; function/var compatibility is
    // intentionally not rejected here.
    let mut lexical: HashMap<String, usize> = HashMap::new();
    let mut curly = 0usize;
    let mut parens = 0usize;
    let mut brackets = 0usize;
    let mut index = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        match token.text.as_str() {
            "let" | "const"
                if curly == 0 && parens == 0 && brackets == 0 && statement_start(tokens, index) =>
            {
                if let Some(name) = tokens.get(index + 1).filter(|token| token.identifier()) {
                    if let Some(previous) = lexical.get(&name.text) {
                        let _ = previous;
                        return Err(program_syntax_error(
                            code,
                            filename,
                            name.start,
                            &format!("Identifier '{}' has already been declared", name.text),
                        ));
                    }
                    lexical.insert(name.text.clone(), name.start);
                }
            }
            "(" => parens += 1,
            ")" => parens = parens.saturating_sub(1),
            "[" => brackets += 1,
            "]" => brackets = brackets.saturating_sub(1),
            "{" => curly += 1,
            "}" => curly = curly.saturating_sub(1),
            _ => {}
        }
        index += 1;
    }
    Ok(())
}

fn has_top_level_return(tokens: &[Token]) -> Option<usize> {
    let mut index = 0usize;
    while index < tokens.len() {
        match tokens[index].text.as_str() {
            "function" | "class" => {
                let mut cursor = index + 1;
                while cursor < tokens.len() && !tokens[cursor].is("{") {
                    cursor += 1;
                }
                index = skip_balanced(tokens, cursor, "{", "}");
                continue;
            }
            "=>" if tokens.get(index + 1).is_some_and(|token| token.is("{")) => {
                index = skip_balanced(tokens, index + 1, "{", "}");
                continue;
            }
            "return" => return Some(tokens[index].start),
            _ => {}
        }
        index += 1;
    }
    None
}

/// Parse a program and list its top-level bindings, strict directive, and
/// final expression offsets.
pub fn scan_program(code: &str, filename: &str) -> Result<ScopedReplScan, ProgramSyntaxError> {
    scan_program_with_using_validation(code, filename, true)
}

pub(crate) fn scan_program_with_using_validation(
    code: &str,
    filename: &str,
    reject_using: bool,
) -> Result<ScopedReplScan, ProgramSyntaxError> {
    if code.starts_with("#!") {
        return Err(program_syntax_error(
            code,
            filename,
            0,
            "Hashbang lines are not supported",
        ));
    }
    if let Some(reserved) = code.find(RESERVED_PREFIX) {
        return Err(program_syntax_error(
            code,
            filename,
            reserved,
            &format!("Names starting with '{RESERVED_PREFIX}' are reserved"),
        ));
    }
    let tokens = lex(code).map_err(|mut error| {
        error.filename = filename.to_owned();
        error.stack = error.stack.replacen("ptc-program.js", filename, 1);
        error
    })?;
    validate_script_tokens(code, filename, &tokens, reject_using)?;
    if let Some(return_offset) = has_top_level_return(&tokens) {
        return Err(program_syntax_error(
            code,
            filename,
            return_offset,
            "Illegal return statement",
        ));
    }
    Ok(ScopedReplScan {
        declarations: scan_tokens(code, &tokens),
        use_strict: leading_use_strict(&tokens),
        final_expression: final_expression(&tokens),
    })
}

/// Build the Script source that copies earlier bindings, exposes read
/// functions, and runs the program. The exact whitespace and generated names
/// are externally observable through syntax locations and stack traces.
pub fn build_program_source(
    code: &str,
    scan: &ScopedReplScan,
    carried: &[ScopedReplBinding],
    strict: bool,
    final_expression: bool,
) -> (String, Vec<ScopedReplBinding>) {
    let copied_only: Vec<ScopedReplBinding> = carried
        .iter()
        .filter(|binding| scan.declares(&binding.name).is_none())
        .cloned()
        .collect();
    let mut bindings = copied_only;
    bindings.extend(
        scan.declarations
            .iter()
            .map(|(name, kind)| ScopedReplBinding {
                name: name.clone(),
                kind: *kind,
            }),
    );
    let copies = carried
        .iter()
        .enumerate()
        .map(|(index, binding)| {
            let keyword = if binding.kind == ScopedReplBindingKind::Var
                || scan.declares(&binding.name).is_some()
            {
                "var"
            } else {
                "let"
            };
            format!(" {keyword} {} = {BINDING_VALUES}[{index}];", binding.name)
        })
        .collect::<String>();
    let getters = if bindings.is_empty() {
        String::new()
    } else {
        format!(
            " {BINDING_GETTERS}.push({});",
            bindings
                .iter()
                .map(|binding| format!("() => {}", binding.name))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let body = match (final_expression, scan.final_expression) {
        (true, Some(final_position)) => format!(
            "{}return {}{{ value: ({}) }}{}",
            &code[..final_position.statement_start],
            &code[final_position.statement_start..final_position.expression_start],
            &code[final_position.expression_start..final_position.expression_end],
            &code[final_position.expression_end..]
        ),
        _ => code.to_owned(),
    };
    let directive = if !strict && scan.use_strict {
        "\"use strict\";"
    } else {
        ""
    };
    let prefix = format!(
        "{}(function ({BINDING_VALUES}, {BINDING_GETTERS}) {{ return async function () {{{directive}{copies}{getters}",
        if strict { "\"use strict\";" } else { "" }
    );
    (format!("{prefix}\n{body}\n}} }})"), bindings)
}

/// Redeclaration facts supplied before running a successfully compiled program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedReplRedeclaration {
    pub name: String,
    pub previous: ScopedReplBindingKind,
    pub current: ScopedReplBindingKind,
}

/// Engine-neutral carried value. The read closure is supplied by the JavaScript
/// engine bridge when one program is adopted into the next compile.
#[derive(Clone)]
pub struct CarriedBinding {
    pub kind: ScopedReplBindingKind,
    pub read: std::sync::Arc<dyn Fn() -> Result<serde_json::Value, String> + Send + Sync>,
}

/// Bookkeeping core of `ScopedReplScopes`. Compilation into executable code is
/// intentionally supplied by an engine adapter; this state machine owns the
/// externally visible carried-binding replacement and redeclaration order.
pub struct ScopedReplScopeState {
    strict: bool,
    bindings: Vec<(String, CarriedBinding)>,
    replaced: BTreeMap<String, (ScopedReplBindingKind, serde_json::Value)>,
    on_redeclaration: Option<Box<dyn Fn(Vec<ScopedReplRedeclaration>) + Send + Sync>>,
}

impl ScopedReplScopeState {
    pub fn new(
        strict: bool,
        on_redeclaration: Option<Box<dyn Fn(Vec<ScopedReplRedeclaration>) + Send + Sync>>,
    ) -> Self {
        Self {
            strict,
            bindings: Vec::new(),
            replaced: BTreeMap::new(),
            on_redeclaration,
        }
    }

    pub fn strict(&self) -> bool {
        self.strict
    }

    /// Compute carried copies and redeclarations exactly as compile does before
    /// invoking the JavaScript compiler.
    pub fn prepare(
        &mut self,
        scan: &ScopedReplScan,
    ) -> (
        Vec<ScopedReplBinding>,
        Vec<serde_json::Value>,
        Vec<ScopedReplRedeclaration>,
    ) {
        let mut carried = Vec::new();
        let mut values = Vec::new();
        let mut redeclarations = Vec::new();
        let mut replaced = BTreeMap::new();
        for (name, binding) in &self.bindings {
            let current = match (binding.read)() {
                Ok(value) => Some((binding.kind, value)),
                Err(_) => self.replaced.get(name).cloned(),
            };
            let Some((kind, value)) = current else {
                continue;
            };
            let declared = scan.declares(name);
            if declared.is_none() || declared == Some(ScopedReplBindingKind::Var) {
                carried.push(ScopedReplBinding {
                    name: name.clone(),
                    kind,
                });
                values.push(value.clone());
            }
            if let Some(current_kind) = declared {
                replaced.insert(name.clone(), (kind, value));
                redeclarations.push(ScopedReplRedeclaration {
                    name: name.clone(),
                    previous: kind,
                    current: current_kind,
                });
            }
        }
        if !redeclarations.is_empty()
            && let Some(report) = &self.on_redeclaration
        {
            report(redeclarations.clone());
        }
        self.replaced = replaced;
        (carried, values, redeclarations)
    }

    /// Adopt the getter set of a program whose body started. Rust callers pass
    /// engine-created readers; unstarted programs must not call this method.
    pub fn adopt(&mut self, bindings: Vec<(String, CarriedBinding)>) {
        self.bindings = bindings;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declarations(code: &str) -> Vec<(String, ScopedReplBindingKind)> {
        scan_program(code, "/work/ptc-program-1.js")
            .unwrap()
            .declarations
    }

    #[test]
    fn records_destructured_top_level_declarations_in_order() {
        let found = declarations(
            "const a = 1; let b = 2; var c = 3\nconst { d, e: [f, , ...g], h = 4, ...i } = o; let [j, k = 5, ...{ length }] = p\nfunction fn() {} class K {}",
        );
        assert!(found.contains(&("a".into(), ScopedReplBindingKind::Const)));
        assert!(found.contains(&("f".into(), ScopedReplBindingKind::Const)));
        assert!(found.contains(&("length".into(), ScopedReplBindingKind::Let)));
        assert!(found.contains(&("fn".into(), ScopedReplBindingKind::Function)));
        assert!(found.contains(&("K".into(), ScopedReplBindingKind::Class)));
    }

    #[test]
    fn generated_source_uses_exact_generated_names_and_shape() {
        let code = "let c = a + b\nc * 2 // done";
        let scan = scan_program(code, "/x.js").unwrap();
        let (source, bindings) = build_program_source(
            code,
            &scan,
            &[ScopedReplBinding {
                name: "a".into(),
                kind: ScopedReplBindingKind::Let,
            }],
            true,
            true,
        );
        assert!(
            source.starts_with("\"use strict\";(function (__$binding_vals, __$binding_getters)")
        );
        assert!(source.contains("__$binding_getters.push(() => a, () => c);"));
        assert_eq!(bindings.len(), 2);
    }
}
