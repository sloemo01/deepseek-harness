//! Text utilities of the command table, ported from
//! `packages/experimental/webworker-runtime/src/shell/programs/text.ts`.
//!
//! Each one reads its operands as files and falls back to standard input, the
//! way its POSIX counterpart does.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::fs_access::{describe_failure, resolve_in};
use super::options::{number_option, parse_options, to_lines};
use super::shell_types::{ProgramDefect, ShellFileSystem, ShellIo, ShellProgram, ShellState};

struct Source {
    name: String,
    text: String,
}

/// Read every operand as a file, reporting the ones that fail; empty operands
/// mean standard input.
fn read_inputs(
    program: &str,
    operands: &[String],
    io: &ShellIo,
    state: &ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> (Vec<Source>, i32) {
    if operands.is_empty() {
        return (
            vec![Source {
                name: "-".to_string(),
                text: io.stdin.clone(),
            }],
            0,
        );
    }
    let mut sources = Vec::new();
    let mut status = 0;
    for operand in operands {
        if operand == "-" {
            sources.push(Source {
                name: "-".to_string(),
                text: io.stdin.clone(),
            });
            continue;
        }
        let path = resolve_in(&state.cwd, operand);
        match fs.read_text(&path) {
            Ok(text) => sources.push(Source {
                name: operand.clone(),
                text,
            }),
            Err(error) => {
                io.err(&format!("{}\n", describe_failure(program, operand, &error)));
                status = 1;
            }
        }
    }
    (sources, status)
}

/// Append a trailing newline unless the text already ends with one.
fn terminated(text: &str) -> String {
    if text.is_empty() || text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    }
}

fn echo(
    argv: &[String],
    io: &ShellIo,
    _state: &mut ShellState,
    _fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let suppress_newline = argv.get(1).map(String::as_str) == Some("-n");
    let words: Vec<String> = argv
        .iter()
        .skip(if suppress_newline { 2 } else { 1 })
        .cloned()
        .collect();
    io.out(&format!(
        "{}{}",
        words.join(" "),
        if suppress_newline { "" } else { "\n" }
    ));
    Ok(0)
}

fn printf(
    argv: &[String],
    io: &ShellIo,
    _state: &mut ShellState,
    _fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let format = argv.get(1).cloned().unwrap_or_default();
    let operands: Vec<String> = argv.iter().skip(2).cloned().collect();
    let mut cursor = 0;
    // The conversions a shell script realistically uses; anything else is left
    // verbatim so the output shows what was not understood.
    let mut rendered = String::new();
    let chars: Vec<char> = format.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '%'
            && index + 1 < chars.len()
            && matches!(chars[index + 1], 's' | 'd' | 'i' | '%')
        {
            let conversion = chars[index + 1];
            if conversion == '%' {
                rendered.push('%');
            } else {
                let value = operands.get(cursor).cloned().unwrap_or_default();
                cursor += 1;
                if conversion == 's' {
                    rendered.push_str(&value);
                } else {
                    rendered.push_str(&parse_int_display(&value));
                }
            }
            index += 2;
            continue;
        }
        rendered.push(chars[index]);
        index += 1;
    }
    let mut out = String::new();
    let rchars: Vec<char> = rendered.chars().collect();
    let mut index = 0;
    while index < rchars.len() {
        if rchars[index] == '\\' && index + 1 < rchars.len() {
            match rchars[index + 1] {
                'n' => {
                    out.push('\n');
                    index += 2;
                    continue;
                }
                't' => {
                    out.push('\t');
                    index += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(rchars[index]);
        index += 1;
    }
    io.out(&out);
    Ok(0)
}

fn parse_int_display(value: &str) -> String {
    // Number.parseInt, then finite-or-zero as the oracle renders it.
    let trimmed = value.trim_start();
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
    if digits.len() <= 1 && !digits.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return "0".to_string();
    }
    match digits.parse::<i64>() {
        Ok(value) => value.to_string(),
        Err(_) => "0".to_string(),
    }
}

fn cat(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let (sources, status) = read_inputs("cat", &options.operands, io, state, fs);
    let mut line = 1;
    for source in &sources {
        if !options.flags.contains("n") {
            io.out(&source.text);
            continue;
        }
        for content in to_lines(&source.text) {
            io.out(&format!("{:>6}\t{content}\n", line));
            line += 1;
        }
    }
    Ok(status)
}

fn head(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &HashSet::from(['n']));
    let count = number_option(&options, "n", 10);
    let (sources, status) = read_inputs("head", &options.operands, io, state, fs);
    for (index, source) in sources.iter().enumerate() {
        if sources.len() > 1 {
            io.out(&format!(
                "{}==> {} <==\n",
                if index > 0 { "\n" } else { "" },
                source.name
            ));
        }
        let lines = to_lines(&source.text);
        let shown: Vec<String> = lines.into_iter().take(count).collect();
        io.out(&terminated(&shown.join("\n")));
    }
    Ok(status)
}

fn tail(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &HashSet::from(['n']));
    let count = number_option(&options, "n", 10);
    let (sources, status) = read_inputs("tail", &options.operands, io, state, fs);
    for (index, source) in sources.iter().enumerate() {
        if sources.len() > 1 {
            io.out(&format!(
                "{}==> {} <==\n",
                if index > 0 { "\n" } else { "" },
                source.name
            ));
        }
        let lines = to_lines(&source.text);
        let start = lines.len().saturating_sub(count);
        let shown: Vec<String> = lines[start..].to_vec();
        io.out(&terminated(&shown.join("\n")));
    }
    Ok(status)
}

fn wc(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let (sources, status) = read_inputs("wc", &options.operands, io, state, fs);
    let selected: Vec<&str> = ["l", "w", "c"]
        .into_iter()
        .filter(|flag| options.flags.contains(*flag))
        .collect();
    let columns: Vec<&str> = if selected.is_empty() {
        vec!["l", "w", "c"]
    } else {
        selected
    };
    for source in &sources {
        let line_count = to_lines(&source.text).len();
        let word_count = source.text.split_whitespace().count();
        let char_count = source.text.chars().count();
        let mut cells = Vec::new();
        for column in &columns {
            let count = match *column {
                "l" => line_count,
                "w" => word_count,
                _ => char_count,
            };
            cells.push(if columns.len() > 1 {
                format!("{count:>8}")
            } else {
                format!("{count:>1}")
            });
        }
        io.out(&format!(
            "{}{}\n",
            cells.join(" "),
            if source.name == "-" {
                String::new()
            } else {
                format!(" {}", source.name)
            }
        ));
    }
    Ok(status)
}

/// Collect every file under one directory, for `grep -r`.
fn walk_files(
    path: &str,
    display: &str,
    into: &mut Vec<(String, String)>,
    fs: &Rc<dyn ShellFileSystem>,
) {
    if let Ok(entries) = fs.list(path) {
        for entry in entries {
            let child = format!(
                "{}{}",
                if path.ends_with('/') {
                    path.to_string()
                } else {
                    format!("{path}/")
                },
                entry.name
            );
            let shown = format!(
                "{}{}",
                if display.ends_with('/') {
                    display.to_string()
                } else {
                    format!("{display}/")
                },
                entry.name
            );
            if entry.directory {
                walk_files(&child, &shown, into, fs);
            } else {
                into.push((child, shown));
            }
        }
    }
}

/// Escape a pattern for literal matching, as the oracle's
/// `/[.*+?^${}()|[\]\\]/g` replacement does.
fn escape_regex(pattern: &str) -> String {
    let mut out = String::new();
    for c in pattern.chars() {
        if matches!(
            c,
            '.' | '*' | '+' | '?' | '^' | '$' | '{' | '}' | '(' | ')' | '|' | '[' | ']' | '\\'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Compile a JavaScript-flavored regex subset with the `regex` crate. The
/// syntax the shell's patterns exercise — literals, classes, quantifiers,
/// alternation, anchors, groups — is shared between the two flavors.
fn compile_regex(source: &str, ignore_case: bool) -> Result<regex::Regex, String> {
    regex::RegexBuilder::new(source)
        .case_insensitive(ignore_case)
        .build()
        .map_err(|error| error.to_string())
}

fn grep(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &HashSet::from(['e']));
    let pattern = options
        .values
        .get("e")
        .cloned()
        .or_else(|| options.operands.first().cloned());
    let targets: Vec<String> = if options.values.get("e").is_none() {
        options.operands.iter().skip(1).cloned().collect()
    } else {
        options.operands.clone()
    };
    let Some(pattern) = pattern else {
        io.err("grep: no pattern given\n");
        return Ok(2);
    };
    // Patterns are JavaScript regular expressions; `-F` matches them literally.
    let source = if options.flags.contains("F") {
        escape_regex(&pattern)
    } else {
        pattern.clone()
    };
    let matcher = match compile_regex(&source, options.flags.contains("i")) {
        Ok(matcher) => matcher,
        Err(error) => {
            io.err(&format!("grep: invalid pattern: {error}\n"));
            return Ok(2);
        }
    };

    let mut sources: Vec<Source> = Vec::new();
    let mut status = 0;
    if targets.is_empty() {
        sources.push(Source {
            name: String::new(),
            text: io.stdin.clone(),
        });
    } else {
        for target in &targets {
            let path = resolve_in(&state.cwd, target);
            if fs.stat(&path).is_some_and(|s| s.directory) {
                if !options.flags.contains("r") && !options.flags.contains("R") {
                    io.err(&format!("grep: {target}: Is a directory\n"));
                    status = status.max(2);
                    continue;
                }
                let mut files = Vec::new();
                walk_files(&path, target, &mut files, fs);
                for (file_path, display) in files {
                    if let Ok(text) = fs.read_text(&file_path) {
                        sources.push(Source {
                            name: display,
                            text,
                        });
                    }
                }
                continue;
            }
            match fs.read_text(&path) {
                Ok(text) => sources.push(Source {
                    name: target.clone(),
                    text,
                }),
                Err(error) => {
                    io.err(&format!("{}\n", describe_failure("grep", target, &error)));
                    status = status.max(2);
                }
            }
        }
    }

    let label = sources.len() > 1 || options.flags.contains("H");
    let mut matched = false;
    for entry in &sources {
        let hits: Vec<(usize, String)> = to_lines(&entry.text)
            .into_iter()
            .enumerate()
            .map(|(index, text)| (index + 1, text))
            .filter(|(_, text)| matcher.is_match(text) != options.flags.contains("v"))
            .collect();
        if !hits.is_empty() {
            matched = true;
        }
        if options.flags.contains("l") {
            if !hits.is_empty() {
                io.out(&format!("{}\n", entry.name));
            }
            continue;
        }
        if options.flags.contains("c") {
            io.out(&format!(
                "{}{}\n",
                if label && !entry.name.is_empty() {
                    format!("{}:", entry.name)
                } else {
                    String::new()
                },
                hits.len()
            ));
            continue;
        }
        for (number, text) in &hits {
            let prefix = format!(
                "{}{}",
                if label && !entry.name.is_empty() {
                    format!("{}:", entry.name)
                } else {
                    String::new()
                },
                if options.flags.contains("n") {
                    format!("{number}:")
                } else {
                    String::new()
                }
            );
            io.out(&format!("{prefix}{text}\n"));
        }
    }
    // `grep` reports "nothing matched" as status 1, distinct from an error.
    Ok(if status != 0 {
        status
    } else if matched {
        0
    } else {
        1
    })
}

fn sort(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let (sources, status) = read_inputs("sort", &options.operands, io, state, fs);
    let mut lines: Vec<String> = sources.iter().flat_map(|s| to_lines(&s.text)).collect();
    if options.flags.contains("n") {
        lines.sort_by(|left, right| {
            parse_float_prefix(left)
                .partial_cmp(&parse_float_prefix(right))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    } else {
        lines.sort();
    }
    if options.flags.contains("r") {
        lines.reverse();
    }
    if options.flags.contains("u") {
        // `new Set` keeps the first occurrence order; the lines are already sorted.
        lines.dedup();
    }
    io.out(&terminated(&lines.join("\n")));
    Ok(status)
}

/// `Number.parseFloat` on a line: a leading float, or zero when none parses.
fn parse_float_prefix(text: &str) -> f64 {
    let trimmed = text.trim_start();
    let mut end = 0;
    let chars: Vec<char> = trimmed.chars().collect();
    let mut seen_digit = false;
    let mut seen_dot = false;
    for (index, c) in chars.iter().enumerate() {
        match c {
            '-' | '+' if index == 0 => end = index + 1,
            '.' if !seen_dot => {
                seen_dot = true;
                end = index + 1;
            }
            d if d.is_ascii_digit() => {
                seen_digit = true;
                end = index + 1;
            }
            _ => break,
        }
    }
    if !seen_digit {
        return 0.0;
    }
    let byte_end = trimmed
        .char_indices()
        .nth(end)
        .map(|(byte, _)| byte)
        .unwrap_or(trimmed.len());
    trimmed[..byte_end].parse::<f64>().unwrap_or(0.0)
}

fn uniq(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let (sources, status) = read_inputs("uniq", &options.operands, io, state, fs);
    let lines: Vec<String> = sources.iter().flat_map(|s| to_lines(&s.text)).collect();
    let mut groups: Vec<(String, usize)> = Vec::new();
    for line in lines {
        if let Some(last) = groups.last_mut() {
            if last.0 == line {
                last.1 += 1;
                continue;
            }
        }
        groups.push((line, 1));
    }
    let selected: Vec<&(String, usize)> = if options.flags.contains("d") {
        groups.iter().filter(|(_, count)| *count > 1).collect()
    } else if options.flags.contains("u") {
        groups.iter().filter(|(_, count)| *count == 1).collect()
    } else {
        groups.iter().collect()
    };
    for (text, count) in selected {
        io.out(&format!(
            "{}{text}\n",
            if options.flags.contains("c") {
                format!("{count:>7} ")
            } else {
                String::new()
            }
        ));
    }
    Ok(status)
}

fn cut(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &HashSet::from(['d', 'f', 'c']));
    let delimiter = options
        .values
        .get("d")
        .cloned()
        .unwrap_or_else(|| "\t".to_string());
    let fields: Vec<usize> = options
        .values
        .get("f")
        .map(|v| {
            v.split(',')
                .filter_map(|field| field.parse::<usize>().ok())
                .collect()
        })
        .unwrap_or_default();
    let characters = options.values.get("c");
    let (sources, status) = read_inputs("cut", &options.operands, io, state, fs);
    if fields.is_empty() && characters.is_none() {
        io.err("cut: expected -f or -c\n");
        return Ok(2);
    }
    for source in &sources {
        for line in to_lines(&source.text) {
            if let Some(range) = characters {
                let mut parts = range.split('-');
                let from = parts.next().unwrap_or("1");
                let start = from.parse::<usize>().unwrap_or(1).max(1);
                let end = match parts.next() {
                    None => start,
                    Some("") => start,
                    Some(to) => to.parse::<usize>().unwrap_or(0),
                };
                let chars: Vec<char> = line.chars().collect();
                let slice: String = chars
                    .iter()
                    .skip(start.saturating_sub(1))
                    .take(end.saturating_sub(start.saturating_sub(1)))
                    .collect();
                io.out(&format!("{slice}\n"));
                continue;
            }
            let parts: Vec<&str> = line.split(delimiter.as_str()).collect();
            let cells: Vec<String> = fields
                .iter()
                .map(|field| {
                    parts
                        .get(field.saturating_sub(1))
                        .copied()
                        .unwrap_or("")
                        .to_string()
                })
                .collect();
            io.out(&format!("{}\n", cells.join(&delimiter)));
        }
    }
    Ok(status)
}

/// Expand one `tr` set: `a-z` becomes every character in that range.
fn character_set(set: &str) -> Vec<char> {
    let characters: Vec<char> = set.chars().collect();
    let mut expanded: Vec<char> = Vec::new();
    let mut index = 0;
    while index < characters.len() {
        let start = characters[index];
        let end = characters.get(index + 2);
        if characters.get(index + 1) == Some(&'-') && end.is_some() {
            let end = *end.unwrap_or(&'-');
            let mut code = start as u32;
            while code <= end as u32 {
                if let Some(c) = char::from_u32(code) {
                    expanded.push(c);
                }
                code += 1;
            }
            index += 3;
            continue;
        }
        expanded.push(start);
        index += 1;
    }
    expanded
}

fn tr(
    argv: &[String],
    io: &ShellIo,
    _state: &mut ShellState,
    _fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let from = options.operands.first().map(|s| character_set(s));
    let to = options.operands.get(1).map(|s| character_set(s));
    let Some(from) = from else {
        io.err("tr: expected a source set\n");
        return Ok(2);
    };
    if options.flags.contains("d") {
        let out: String = io.stdin.chars().filter(|c| !from.contains(c)).collect();
        io.out(&out);
        return Ok(0);
    }
    let Some(to) = to else {
        io.err("tr: expected a replacement set\n");
        return Ok(2);
    };
    if to.is_empty() {
        io.err("tr: expected a replacement set\n");
        return Ok(2);
    }
    let out: String = io
        .stdin
        .chars()
        .map(|c| match from.iter().position(|&f| f == c) {
            Some(index) => to[index.min(to.len() - 1)],
            None => c,
        })
        .collect();
    io.out(&out);
    Ok(0)
}

/// `sed` accepts only the substitute command; anything else is reported, not
/// guessed at.
fn sed(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &HashSet::from(['e']));
    let script = options
        .values
        .get("e")
        .cloned()
        .or_else(|| options.operands.first().cloned());
    let targets: Vec<String> = if options.values.get("e").is_none() {
        options.operands.iter().skip(1).cloned().collect()
    } else {
        options.operands.clone()
    };
    // /^s(.)(.*?[^\\])?\1(.*?)\1([gi]*)$/
    let parsed = parse_substitute(script.as_deref().unwrap_or(""));
    let Some((pattern, replacement, modifiers)) = parsed else {
        io.err("sed: only substitution scripts (s/pattern/replacement/) run in the worker host\n");
        return Ok(2);
    };
    let global = modifiers.contains('g');
    let ignore_case = modifiers.contains('i');
    let matcher = match compile_regex(&pattern, ignore_case) {
        Ok(matcher) => matcher,
        Err(error) => {
            io.err(&format!("sed: invalid pattern: {error}\n"));
            return Ok(2);
        }
    };
    let (sources, status) = read_inputs("sed", &targets, io, state, fs);
    for source in &sources {
        for line in to_lines(&source.text) {
            // The replacement's `\N` is JavaScript's `$N` group reference.
            let replacement = rewrite_sed_replacement(&replacement);
            let out = if global {
                matcher.replace_all(&line, replacement.as_str()).to_string()
            } else {
                matcher.replace(&line, replacement.as_str()).to_string()
            };
            io.out(&format!("{out}\n"));
        }
    }
    Ok(status)
}

/// Parse `s<pattern><sep><replacement><sep><flags>` with the oracle's regexp
/// shape: `s`, any delimiter, a pattern not ending in a bare backslash, the
/// replacement, then `gi` flags.
fn parse_substitute(script: &str) -> Option<(String, String, String)> {
    let chars: Vec<char> = script.chars().collect();
    if chars.first() != Some(&'s') || chars.len() < 4 {
        return None;
    }
    let delimiter = chars[1];
    // Find the two unescaped delimiter occurrences after index 2.
    let mut fields: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut index = 2;
    let mut parts = 0;
    while index < chars.len() && parts < 2 {
        let c = chars[index];
        if c == '\\' && index + 1 < chars.len() {
            current.push(c);
            current.push(chars[index + 1]);
            index += 2;
            continue;
        }
        if c == delimiter {
            fields.push(std::mem::take(&mut current));
            parts += 1;
            index += 1;
            continue;
        }
        current.push(c);
        index += 1;
    }
    if parts < 2 {
        return None;
    }
    // The rest must be only `gi` flags.
    let modifiers: String = chars[index..].iter().collect();
    if !modifiers.chars().all(|c| c == 'g' || c == 'i') {
        return None;
    }
    let mut pattern = fields.first().cloned().unwrap_or_default();
    let replacement = fields.get(1).cloned().unwrap_or_default();
    // Rust regex syntax treats `\/` as an escape error; the oracle's JavaScript
    // regex treats it as a literal `/`. Unescape delimiter escapes in the pattern.
    let delimiter_string = delimiter.to_string();
    let escaped = format!("\\{delimiter_string}");
    if pattern.contains(&escaped) {
        pattern = pattern.replace(&escaped, &delimiter_string);
    }
    Some((pattern, replacement, modifiers))
}

/// Rewrite the replacement's `\N` backreferences into the `regex` crate's
/// `$N` form, matching the oracle's `.replace(/\\(\d)/g, '$$$1')`.
fn rewrite_sed_replacement(replacement: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = replacement.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '\\' && index + 1 < chars.len() && chars[index + 1].is_ascii_digit() {
            out.push('$');
            out.push(chars[index + 1]);
            index += 2;
            continue;
        }
        // `$` is special in regex replacements; escape bare dollars.
        if chars[index] == '$' {
            out.push('$');
            out.push('$');
            index += 1;
            continue;
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn tee(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    io.out(&io.stdin.clone());
    for operand in &options.operands {
        let path = resolve_in(&state.cwd, operand);
        if let Err(error) = fs.write_text(&path, &io.stdin, options.flags.contains("a")) {
            io.err(&format!("{}\n", describe_failure("tee", operand, &error)));
            return Ok(1);
        }
    }
    Ok(0)
}

fn wrap(
    f: fn(
        &[String],
        &ShellIo,
        &mut ShellState,
        &Rc<dyn ShellFileSystem>,
    ) -> Result<i32, ProgramDefect>,
) -> ShellProgram {
    Rc::new(f)
}

/// The text utilities, keyed by the name a command line uses.
pub fn text_programs() -> HashMap<String, ShellProgram> {
    let mut table: HashMap<String, ShellProgram> = HashMap::new();
    table.insert("echo".to_string(), wrap(echo));
    table.insert("printf".to_string(), wrap(printf));
    table.insert("cat".to_string(), wrap(cat));
    table.insert("head".to_string(), wrap(head));
    table.insert("tail".to_string(), wrap(tail));
    table.insert("wc".to_string(), wrap(wc));
    table.insert("grep".to_string(), wrap(grep));
    table.insert("sort".to_string(), wrap(sort));
    table.insert("uniq".to_string(), wrap(uniq));
    table.insert("cut".to_string(), wrap(cut));
    table.insert("tr".to_string(), wrap(tr));
    table.insert("sed".to_string(), wrap(sed));
    table.insert("tee".to_string(), wrap(tee));
    table
}
