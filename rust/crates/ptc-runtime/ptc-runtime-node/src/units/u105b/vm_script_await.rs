//! Top-level-await transformation for complete VM Script submissions.
//!
//! Node implements this transform over an acorn AST. The Rust migration uses
//! the crate's declaration-oriented lexer and applies the same source-editing
//! contract: declarations are hoisted outside the async arrow, copied var/let
//! bindings become assignment expressions inside it, and the final expression
//! is boxed as `{ value: ... }` so Promise assimilation cannot unwrap it twice.

use super::scoped_repl::{
    ProgramSyntaxError, ScopedReplBindingKind, lex, parse_pattern, program_syntax_error,
    scan_program_with_using_validation, statement_start,
};

#[derive(Debug, Clone)]
struct Edit {
    position: usize,
    remove: usize,
    insert: String,
}

fn apply_edits(source: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|edit| edit.position);
    let mut output = String::with_capacity(source.len() + 256);
    let mut cursor = 0usize;
    for edit in edits {
        if edit.position < cursor {
            continue;
        }
        output.push_str(&source[cursor..edit.position]);
        output.push_str(&edit.insert);
        cursor = edit.position + edit.remove;
    }
    output.push_str(&source[cursor..]);
    output
}

fn insert(position: usize, text: impl Into<String>) -> Edit {
    Edit {
        position,
        remove: 0,
        insert: text.into(),
    }
}

fn replace(position: usize, remove: usize, text: impl Into<String>) -> Edit {
    Edit {
        position,
        remove,
        insert: text.into(),
    }
}

/// True when the token stream is balanced enough for the source transform to
/// be meaningful. Full grammar validation remains the VM compiler's behavior.
fn balanced(tokens: &[super::scoped_repl::Token]) -> bool {
    let mut stack = Vec::new();
    for token in tokens {
        match token.text.as_str() {
            "(" | "[" | "{" => stack.push(token.text.clone()),
            ")" if stack.pop().as_deref() != Some("(") => return false,
            "]" if stack.pop().as_deref() != Some("[") => return false,
            "}" if stack.pop().as_deref() != Some("{") => return false,
            _ => {}
        }
    }
    stack.is_empty()
}

fn skip_body(tokens: &[super::scoped_repl::Token], open_index: usize) -> usize {
    let (open, close) = if tokens.get(open_index).is_some_and(|token| token.is("[")) {
        ("[", "]")
    } else if tokens.get(open_index).is_some_and(|token| token.is("{")) {
        ("{", "}")
    } else {
        return open_index;
    };
    let mut depth = 0usize;
    let mut index = open_index;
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

fn class_computed_key_contains_await(
    tokens: &[super::scoped_repl::Token],
    open_index: usize,
) -> bool {
    if !tokens.get(open_index).is_some_and(|token| token.is("{")) {
        return false;
    }
    let mut cursor = open_index + 1;
    while cursor < tokens.len() {
        if tokens[cursor].is("}") {
            return false;
        }
        if tokens[cursor].is("[") {
            let end = skip_body(tokens, cursor);
            if tokens[cursor..end.min(tokens.len())]
                .iter()
                .any(|token| token.is("await"))
            {
                return true;
            }
            cursor = end;
            continue;
        }
        if tokens[cursor].is("{") {
            cursor = skip_body(tokens, cursor);
            continue;
        }
        cursor += 1;
    }
    false
}

fn declaration_boundaries(
    tokens: &[super::scoped_repl::Token],
    start: usize,
    iterable_for: bool,
) -> (Vec<(usize, usize, bool)>, usize) {
    let mut declarators = Vec::new();
    let mut segment_start = start + 1;
    let mut index = segment_start;
    let mut parens = 0usize;
    let mut brackets = 0usize;
    let mut braces = 0usize;
    let mut saw_equals = false;
    while index < tokens.len() {
        let text = tokens[index].text.as_str();
        let depth_zero = parens == 0 && brackets == 0 && braces == 0;
        if depth_zero && text == "=" {
            saw_equals = true;
        }
        if iterable_for && depth_zero && (text == "in" || text == "of") {
            declarators.push((segment_start, index, saw_equals));
            return (declarators, index);
        }
        if depth_zero && (text == "," || text == ";") {
            declarators.push((segment_start, index, saw_equals));
            saw_equals = false;
            if text == ";" {
                return (declarators, index + 1);
            }
            segment_start = index + 1;
            index += 1;
            continue;
        }
        if depth_zero
            && tokens[index].line_break_before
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
            )
        {
            declarators.push((segment_start, index, saw_equals));
            return (declarators, index);
        }
        match text {
            "(" => parens += 1,
            ")" => parens = parens.saturating_sub(1),
            "[" => brackets += 1,
            "]" => brackets = brackets.saturating_sub(1),
            "{" => braces += 1,
            "}" => {
                if depth_zero {
                    declarators.push((segment_start, index, saw_equals));
                    return (declarators, index);
                }
                braces = braces.saturating_sub(1);
            }
            _ => {}
        }
        index += 1;
    }
    if segment_start < tokens.len() {
        declarators.push((segment_start, tokens.len(), saw_equals));
    }
    (declarators, tokens.len())
}

fn in_iterable_for_header(tokens: &[super::scoped_repl::Token], declaration: usize) -> bool {
    // Only `for-in`/`for-of` heads receive Node's special removal of `var`.
    // A plain `for (;;)` reaches its first semicolon before either keyword.
    let mut depth = 0usize;
    let mut index = declaration + 1;
    while index < tokens.len() {
        let token = &tokens[index];
        match token.text.as_str() {
            "(" => depth += 1,
            ")" => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            ";" if depth == 0 => return false,
            "in" | "of" if depth == 0 => return true,
            _ => {}
        }
        index += 1;
    }
    false
}

fn collect_pattern_names(
    tokens: &[super::scoped_repl::Token],
    range: (usize, usize),
) -> Vec<String> {
    let mut names = Vec::new();
    let end = parse_pattern(tokens, range.0, &mut names);
    if end <= range.1 { names } else { Vec::new() }
}

/// Transform top-level await using Node's retained-declaration and boxed-result
/// convention. `Ok(None)` means native compilation errors or native untransformed
/// execution must apply, exactly as a null return does in TypeScript.
pub fn process_top_level_await(src: &str) -> Result<Option<String>, ProgramSyntaxError> {
    let filename = "ptc-program.js";
    let tokens = lex(src).map_err(|mut error| {
        error.filename = filename.to_owned();
        error
    })?;
    if tokens.is_empty() {
        return Ok(None);
    }
    if !balanced(&tokens) {
        return Err(program_syntax_error(
            src,
            filename,
            src.len().saturating_sub(1),
            "Unexpected end of input",
        ));
    }

    let mut contains_await = false;
    let mut contains_return = false;
    let mut index = 0usize;
    while index < tokens.len() {
        match tokens[index].text.as_str() {
            "function" | "class" => {
                // Nested function/class bodies have their own await and return
                // scopes. Computed class keys execute during class definition,
                // so they remain part of the outer async body.
                let mut cursor = index + 1;
                while cursor < tokens.len() && !tokens[cursor].is("{") {
                    cursor += 1;
                }
                if tokens[index].is("class") && class_computed_key_contains_await(&tokens, cursor) {
                    contains_await = true;
                }
                if cursor < tokens.len() {
                    let mut depth = 0usize;
                    while cursor < tokens.len() {
                        if tokens[cursor].is("{") {
                            depth += 1;
                        } else if tokens[cursor].is("}") {
                            depth -= 1;
                            if depth == 0 {
                                cursor += 1;
                                break;
                            }
                        }
                        cursor += 1;
                    }
                    index = cursor;
                    continue;
                }
            }
            "=>" => {
                if tokens.get(index + 1).is_some_and(|token| token.is("{")) {
                    let mut cursor = index + 1;
                    let mut depth = 0usize;
                    while cursor < tokens.len() {
                        if tokens[cursor].is("{") {
                            depth += 1;
                        } else if tokens[cursor].is("}") {
                            depth -= 1;
                            if depth == 0 {
                                cursor += 1;
                                break;
                            }
                        }
                        cursor += 1;
                    }
                    index = cursor;
                    continue;
                }
            }
            "await" => contains_await = true,
            "return" => contains_return = true,
            _ => {}
        }
        index += 1;
    }
    if !contains_await || contains_return {
        return Ok(None);
    }

    let scan = match scan_program_with_using_validation(src, filename, false) {
        Ok(scan) => scan,
        Err(_) => return Ok(None),
    };
    let mut edits = Vec::new();
    let mut hoisted: Vec<(ScopedReplBindingKind, String)> = Vec::new();

    // Rewrite top-level variable declarations as assignment expressions and
    // hoist their names. Function/class bodies are skipped by the same simple
    // delimiter machine used for await detection above.
    index = 0;
    let mut curly = 0usize;
    let mut parens = 0usize;
    let mut brackets = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        match token.text.as_str() {
            "function" if statement_start(&tokens, index) => {
                let mut cursor = index + 1;
                if tokens.get(cursor).is_some_and(|token| token.is("*")) {
                    cursor += 1;
                }
                if let Some(name) = tokens.get(cursor).filter(|token| token.identifier()) {
                    edits.push(insert(
                        token.start,
                        format!("this.{} = {}; ", name.text, name.text),
                    ));
                    hoisted.push((ScopedReplBindingKind::Var, name.text.clone()));
                }
                while cursor < tokens.len() && !tokens[cursor].is("{") {
                    cursor += 1;
                }
                index = skip_body(&tokens, cursor);
                continue;
            }
            "class" if statement_start(&tokens, index) => {
                let mut cursor = index + 1;
                if let Some(name) = tokens.get(cursor).filter(|token| token.identifier()) {
                    edits.push(insert(token.start, format!("{}=", name.text)));
                    hoisted.push((ScopedReplBindingKind::Let, name.text.clone()));
                }
                while cursor < tokens.len() && !tokens[cursor].is("{") {
                    cursor += 1;
                }
                index = skip_body(&tokens, cursor);
                continue;
            }
            "function" | "class" => {
                // Function expressions and class expressions/bodies have their
                // own declaration scopes; only declaration keywords receive
                // hoisting edits above.
                let mut cursor = index + 1;
                while cursor < tokens.len() && !tokens[cursor].is("{") {
                    cursor += 1;
                }
                index = skip_body(&tokens, cursor);
                continue;
            }
            "=>" if tokens.get(index + 1).is_some_and(|token| token.is("{")) => {
                index = skip_body(&tokens, index + 1);
                continue;
            }
            "using" if curly == 0 && parens == 0 && brackets == 0 => {
                return Err(program_syntax_error(
                    src,
                    filename,
                    token.start,
                    "Put using declarations inside a block; Script evaluations do not retain disposable bindings",
                ));
            }
            "var" => {
                let kind_text = token.text.clone();
                let iterable = in_iterable_for_header(&tokens, index);
                let (declarators, end) = declaration_boundaries(&tokens, index, iterable);
                if !iterable {
                    let replacement = if declarators.len() == 1 {
                        "void"
                    } else {
                        "void ("
                    };
                    edits.push(replace(token.start, kind_text.len(), replacement));
                    for (position, (start, end, initialized)) in declarators.iter().enumerate() {
                        let start_token = tokens.get(*start);
                        let end_token = if *end > *start {
                            tokens.get(end - 1)
                        } else {
                            None
                        };
                        if let (Some(start_token), Some(end_token)) = (start_token, end_token) {
                            edits.push(insert(start_token.start, "("));
                            edits.push(insert(
                                end_token.end,
                                if *initialized { ")" } else { "=undefined)" },
                            ));
                            if declarators.len() != 1 && position + 1 == declarators.len() {
                                edits.push(insert(end_token.end, ")"));
                            }
                            for name in collect_pattern_names(&tokens, (*start, *end)) {
                                hoisted.push((ScopedReplBindingKind::Var, name));
                            }
                        }
                    }
                } else {
                    edits.push(replace(token.start, kind_text.len(), ""));
                    for (start, end, _) in &declarators {
                        for name in collect_pattern_names(&tokens, (*start, *end)) {
                            hoisted.push((ScopedReplBindingKind::Var, name));
                        }
                    }
                }
                index = end;
                continue;
            }
            "let" | "const" if curly == 0 && parens == 0 && brackets == 0 => {
                let kind_text = token.text.clone();
                let (declarators, end) = declaration_boundaries(&tokens, index, false);
                let replacement = if declarators.len() == 1 {
                    "void"
                } else {
                    "void ("
                };
                edits.push(replace(token.start, kind_text.len(), replacement));
                for (position, (start, end, initialized)) in declarators.iter().enumerate() {
                    let start_token = tokens.get(*start);
                    let end_token = if *end > *start {
                        tokens.get(end - 1)
                    } else {
                        None
                    };
                    if let (Some(start_token), Some(end_token)) = (start_token, end_token) {
                        edits.push(insert(start_token.start, "("));
                        edits.push(insert(
                            end_token.end,
                            if *initialized { ")" } else { "=undefined)" },
                        ));
                        if declarators.len() != 1 && position + 1 == declarators.len() {
                            edits.push(insert(end_token.end, ")"));
                        }
                        for name in collect_pattern_names(&tokens, (*start, *end)) {
                            hoisted.push((ScopedReplBindingKind::Let, name));
                        }
                    }
                }
                index = end;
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

    if let Some(final_position) = scan.final_expression {
        edits.push(insert(final_position.statement_start, "return "));
        edits.push(insert(final_position.expression_start, "{ value: ("));
        edits.push(insert(final_position.expression_end, ") }"));
    }

    let mut hoist_prefix = String::new();
    let mut seen = std::collections::BTreeSet::new();
    for (kind, name) in hoisted {
        if seen.insert((kind, name.clone())) {
            hoist_prefix.push_str(kind.as_str());
            hoist_prefix.push(' ');
            hoist_prefix.push_str(&name);
            hoist_prefix.push_str("; ");
        }
    }
    let transformed = apply_edits(src, edits);
    Ok(Some(format!(
        "{hoist_prefix}(async () => {{ {transformed} }})()"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_nested_await_and_top_level_return_untransformed() {
        assert!(
            process_top_level_await("async function nested() { await 1 }\n")
                .unwrap()
                .is_none()
        );
        assert!(
            process_top_level_await("return await 1\n")
                .unwrap()
                .is_none()
        );
        assert!(process_top_level_await("\n").unwrap().is_none());
    }

    #[test]
    fn wraps_top_level_await_and_boxes_final_expression() {
        let transformed = process_top_level_await("let x = await Promise.resolve(1); x\n")
            .unwrap()
            .unwrap();
        assert!(transformed.starts_with("let x; (async () => {"));
        assert!(transformed.contains("void (x = await Promise.resolve(1))"));
        assert!(transformed.contains("return { value: (x) }"));
    }
}
