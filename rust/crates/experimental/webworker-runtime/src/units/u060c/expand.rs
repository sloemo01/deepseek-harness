//! Word expansion, ported from
//! `packages/experimental/webworker-runtime/src/shell/expand.ts`.
//!
//! One parsed argument becomes the zero or more fields a program receives in
//! its argv. Covers the segment kinds the grammar produces — literal text,
//! variables (with `:-` / `:+` forms), command substitution, arithmetic, and
//! globs matched against the VFS.

use std::rc::Rc;

use super::posix::resolve2;
use super::shell_parse::{ArgumentSegment, ArithmeticExpression, ShellLine, ValueArgument};
use super::shell_types::{ShellFileSystem, ShellState};

/// Read one variable the way `$name` does.
///
/// Shell variables shadow the environment, and the specials report what a
/// shell without job control or positional parameters can honestly report.
pub fn read_variable(state: &ShellState, name: &str) -> Option<String> {
    match name {
        "?" => Some(state.last_status.to_string()),
        // The worker host runs the whole tree as pid 1; `$$` reports it verbatim.
        "$" => Some("1".to_string()),
        "0" => Some("bash".to_string()),
        // No positional parameters reach a `bash -c` command line here.
        "#" => Some("0".to_string()),
        "@" | "*" => Some(String::new()),
        _ => state
            .variables
            .get(name)
            .cloned()
            .or_else(|| state.environment.get(name).cloned()),
    }
}

/// Format one arithmetic result the way JavaScript's `String(number)` does for
/// the values shell arithmetic produces: integers without a fraction, and
/// `NaN` for a division of zero by zero.
pub fn js_number(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if value.fract() == 0.0 && value.abs() < 1e21 {
        return format!("{}", value as i64);
    }
    let text = format!("{value}");
    text
}

/// `Number.parseInt(text, 10) || 0`: leading whitespace and sign, then a digit
/// run; anything else is zero.
fn parse_int_js(text: &str) -> f64 {
    let trimmed = text.trim_start();
    let mut digits = String::new();
    for (index, c) in trimmed.chars().enumerate() {
        if index == 0 && (c == '-' || c == '+') {
            digits.push(c);
            continue;
        }
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            break;
        }
    }
    if digits.is_empty() || digits == "-" || digits == "+" {
        return 0.0;
    }
    digits.parse::<f64>().unwrap_or(0.0).trunc()
}

/// Evaluate `$(( … ))`.
pub fn arithmetic(expression: &ArithmeticExpression, state: &ShellState) -> f64 {
    match expression {
        ArithmeticExpression::Number(value) => *value,
        ArithmeticExpression::Variable(name) => {
            parse_int_js(&read_variable(state, name).unwrap_or_else(|| "0".to_string()))
        }
        ArithmeticExpression::Addition(left, right) => {
            arithmetic(left, state) + arithmetic(right, state)
        }
        ArithmeticExpression::Subtraction(left, right) => {
            arithmetic(left, state) - arithmetic(right, state)
        }
        ArithmeticExpression::Multiplication(left, right) => {
            arithmetic(left, state) * arithmetic(right, state)
        }
        ArithmeticExpression::Division(left, right) => {
            // IEEE division already matches JavaScript: nonzero over zero is
            // ±Infinity, zero over zero is NaN, and truncation is a no-op on both.
            (arithmetic(left, state) / arithmetic(right, state)).trunc()
        }
    }
}

/// Match one path segment against a glob pattern, the subset of `picomatch`
/// the shell's words exercise: `*`, `?`, character classes `[abc]`, ranges
/// `[a-z]`, negated classes `[!…]` / `[^…]`. Matching is against a single
/// path segment, so `*` never crosses `/` — there is no `/` to cross.
pub fn segment_matches(pattern: &str, name: &str, dot: bool) -> bool {
    if !dot && name.starts_with('.') {
        return false;
    }
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = name.chars().collect();
    match_recursive(&pattern, 0, &text, 0)
}

fn match_recursive(pattern: &[char], mut p: usize, text: &[char], mut t: usize) -> bool {
    while p < pattern.len() {
        match pattern[p] {
            '*' => {
                // Collapse consecutive stars; try every split.
                while p + 1 < pattern.len() && pattern[p + 1] == '*' {
                    p += 1;
                }
                if p + 1 == pattern.len() {
                    return true;
                }
                for skip in 0..=(text.len() - t) {
                    if match_recursive(pattern, p + 1, text, t + skip) {
                        return true;
                    }
                }
                return false;
            }
            '?' => {
                if t >= text.len() {
                    return false;
                }
                p += 1;
                t += 1;
            }
            '[' => {
                if t >= text.len() {
                    return false;
                }
                let mut cursor = p + 1;
                let negated =
                    cursor < pattern.len() && (pattern[cursor] == '!' || pattern[cursor] == '^');
                if negated {
                    cursor += 1;
                }
                let mut matched = false;
                let mut first = true;
                while cursor < pattern.len() && (first || pattern[cursor] != ']') {
                    first = false;
                    if cursor + 2 < pattern.len()
                        && pattern[cursor + 1] == '-'
                        && pattern[cursor + 2] != ']'
                    {
                        let lo = pattern[cursor];
                        let hi = pattern[cursor + 2];
                        if text[t] >= lo && text[t] <= hi {
                            matched = true;
                        }
                        cursor += 3;
                    } else {
                        if pattern[cursor] == text[t] {
                            matched = true;
                        }
                        cursor += 1;
                    }
                }
                if cursor >= pattern.len() {
                    // Unterminated class: picomatch treats `[` literally.
                    if text[t] != '[' {
                        return false;
                    }
                    p += 1;
                    t += 1;
                    continue;
                }
                if matched == negated {
                    return false;
                }
                p = cursor + 1;
                t += 1;
            }
            c => {
                if t >= text.len() || text[t] != c {
                    return false;
                }
                p += 1;
                t += 1;
            }
        }
    }
    t == text.len()
}

/// Everything expansion needs that the argument itself cannot supply.
pub struct ExpansionContext<'a> {
    pub state: &'a ShellState,
    /// The filesystem globs match against.
    pub fs: &'a Rc<dyn ShellFileSystem>,
    /// Run one nested command line and return its standard output, trailing
    /// newlines already stripped.
    pub substitute: Rc<dyn Fn(&ShellLine) -> String + 'a>,
}

/// Expand one glob against the filesystem, one path segment at a time.
///
/// Matches keep the pattern's own spelling: a relative pattern yields relative
/// paths, so `ls *.ts` prints what the model typed.
pub fn expand_glob(pattern: &str, cwd: &str, fs: &Rc<dyn ShellFileSystem>) -> Vec<String> {
    let absolute = pattern.starts_with('/');
    let segments: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let safe_list = |path: &str| -> Vec<(String, bool)> {
        fs.list(path)
            .map(|entries| entries.into_iter().map(|e| (e.name, e.directory)).collect())
            .unwrap_or_default()
    };
    // Each frontier entry pairs the directory to search with the prefix that
    // reproduces the caller's spelling for anything found under it.
    let mut frontier: Vec<(String, String)> = vec![(
        if absolute {
            "/".to_string()
        } else {
            cwd.to_string()
        },
        if absolute {
            "/".to_string()
        } else {
            String::new()
        },
    )];
    for (index, segment) in segments.iter().enumerate() {
        let last = index == segments.len() - 1;
        let mut next: Vec<(String, String)> = Vec::new();
        for (path, display) in &frontier {
            if *segment == "**" {
                // `**` stands for this directory and every directory below it.
                let mut stack = vec![(path.clone(), display.clone())];
                while let Some((current_path, current_display)) = stack.pop() {
                    next.push((current_path.clone(), current_display.clone()));
                    for (name, directory) in safe_list(&current_path) {
                        if directory {
                            stack.push((
                                resolve2(&current_path, &name),
                                format!("{current_display}{name}/"),
                            ));
                        }
                    }
                }
                continue;
            }
            if !crate::units::u060c::shell_parse::is_glob_pattern(segment) {
                let candidate = resolve2(path, segment);
                if fs.stat(&candidate).is_none() {
                    continue;
                }
                next.push((
                    candidate,
                    format!("{display}{segment}{}", if last { "" } else { "/" }),
                ));
                continue;
            }
            let dot = segment.starts_with('.');
            for (name, directory) in safe_list(path) {
                if !segment_matches(segment, &name, dot) {
                    continue;
                }
                if !last && !directory {
                    continue;
                }
                next.push((
                    resolve2(path, &name),
                    format!("{display}{name}{}", if last { "" } else { "/" }),
                ));
            }
        }
        frontier = next;
    }
    // A `**` frontier carries trailing separators from its own expansion; the
    // shell reports directory matches without one.
    let mut matches: Vec<String> = frontier
        .into_iter()
        .map(|(_, display)| display.trim_end_matches('/').to_string())
        .filter(|m| !m.is_empty())
        .collect();
    matches.sort();
    matches.dedup();
    matches
}

/// Expand one argument into fields.
///
/// Unquoted expansions split on whitespace the way a shell does, so
/// `cat $FILES` with two names runs `cat` with two arguments while
/// `cat "$FILES"` runs it with one.
pub fn expand_argument(argument: &ValueArgument, context: &ExpansionContext) -> Vec<String> {
    let mut fields: Vec<String> = Vec::new();
    // `None` means "no field started yet": an unset unquoted variable must
    // contribute nothing rather than an empty argument.
    let mut current: Option<String> = None;

    fn append(current: &mut Option<String>, text: &str) {
        match current {
            Some(existing) => existing.push_str(text),
            None => *current = Some(text.to_string()),
        }
    }

    fn append_split(current: &mut Option<String>, fields: &mut Vec<String>, text: &str) {
        // Split on whitespace runs exactly as the oracle's `/\s+/`.
        let parts: Vec<&str> = split_whitespace_js(text);
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                if let Some(existing) = current.take() {
                    fields.push(existing);
                }
            }
            if !part.is_empty() {
                append(current, part);
            }
        }
    }

    for segment in &argument.segments {
        match segment {
            ArgumentSegment::Text { text } => append(&mut current, text),
            ArgumentSegment::Arithmetic {
                arithmetic: expression,
            } => append(
                &mut current,
                &js_number(arithmetic(expression, context.state)),
            ),
            ArgumentSegment::Variable {
                name,
                default_value,
                alternative_value,
                quoted,
            } => {
                let value = expand_variable(name, default_value, alternative_value, context);
                if *quoted {
                    append(&mut current, &value);
                } else {
                    append_split(&mut current, &mut fields, &value);
                }
            }
            ArgumentSegment::Shell { shell, quoted } => {
                let output = (context.substitute)(shell);
                if *quoted {
                    append(&mut current, &output);
                } else {
                    append_split(&mut current, &mut fields, &output);
                }
            }
            ArgumentSegment::Glob { pattern } => {
                let matches = expand_glob(pattern, &context.state.cwd, context.fs);
                if matches.is_empty() {
                    // No match: a POSIX shell passes the pattern through unchanged.
                    append(&mut current, pattern);
                } else {
                    for (index, m) in matches.iter().enumerate() {
                        if index > 0 {
                            if let Some(existing) = current.take() {
                                fields.push(existing);
                            }
                        }
                        append(&mut current, m);
                    }
                }
            }
        }
    }
    if let Some(existing) = current {
        fields.push(existing);
    }
    fields
}

/// Split exactly as JavaScript's `text.split(/\s+/)` does: leading and
/// trailing whitespace produce empty entries, which the caller's empty-part
/// rule then skips — but the leading empty still counts as a split boundary.
fn split_whitespace_js(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut index = 0;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let len = text.len();
    while index < chars.len() {
        if chars[index].1.is_whitespace() {
            let byte = chars[index].0;
            parts.push(&text[start..byte]);
            // consume the whole whitespace run? No: JavaScript's split on /\s+/
            // treats the run as one separator. Consume the run.
            let mut end = index;
            while end < chars.len() && chars[end].1.is_whitespace() {
                end += 1;
            }
            let next_byte = if end < chars.len() { chars[end].0 } else { len };
            start = next_byte;
            index = end;
        } else {
            index += 1;
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Resolve one `${name}` segment, including its `:-` and `:+` alternatives.
fn expand_variable(
    name: &str,
    default_value: &Option<Vec<ValueArgument>>,
    alternative_value: &Option<Vec<ValueArgument>>,
    context: &ExpansionContext,
) -> String {
    let value = read_variable(context.state, name);
    let set = value.as_deref().is_some_and(|v| !v.is_empty());
    if !set {
        if let Some(operand) = default_value {
            return join_arguments(operand, context);
        }
    }
    if set {
        if let Some(operand) = alternative_value {
            return join_arguments(operand, context);
        }
    }
    value.unwrap_or_default()
}

/// Expand a `:-` / `:+` operand, which is itself a list of arguments.
fn join_arguments(operand: &[ValueArgument], context: &ExpansionContext) -> String {
    let mut parts: Vec<String> = Vec::new();
    for argument in operand {
        parts.extend(expand_argument(argument, context));
    }
    parts.join(" ")
}
