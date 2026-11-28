//! Argument splitting shared by the command table, ported from
//! `packages/experimental/webworker-runtime/src/shell/programs/options.ts`.
//!
//! Short flags (bundled or separate), long flags, `--`, and the operands that
//! follow.

use std::collections::{HashMap, HashSet};

/// One parsed argv: which flags were given, and what is left to act on.
#[derive(Debug, Clone, Default)]
pub struct ParsedOptions {
    /// Every short letter and long name seen, without their dashes.
    pub flags: HashSet<String>,
    /// Values of flags that take one (`-n 5` and `--name=x` both land here).
    pub values: HashMap<String, String>,
    /// Everything that is not a flag, in order.
    pub operands: Vec<String>,
}

/// Split one program's arguments.
///
/// A short letter listed in `valued` consumes the rest of its token (`-n5`) or
/// the next argument (`-n 5`); every other letter is a plain flag, so `-rn`
/// sets both `r` and `n`.
pub fn parse_options(argv: &[String], valued: &HashSet<char>) -> ParsedOptions {
    let mut flags = HashSet::new();
    let mut values = HashMap::new();
    let mut operands = Vec::new();
    let rest: Vec<String> = argv.iter().skip(1).cloned().collect();
    let mut literal = false;
    let mut index = 0;
    while index < rest.len() {
        let argument = rest[index].clone();
        if literal || argument == "-" || !argument.starts_with('-') {
            operands.push(argument);
            index += 1;
            continue;
        }
        if argument == "--" {
            literal = true;
            index += 1;
            continue;
        }
        if let Some(long) = argument.strip_prefix("--") {
            let (name, value) = split_long(long);
            flags.insert(name.clone());
            if let Some(value) = value {
                values.insert(name, value);
            }
            index += 1;
            continue;
        }
        let chars: Vec<char> = argument.chars().collect();
        let mut cursor = 1;
        let mut advanced = false;
        while cursor < chars.len() {
            let letter = chars[cursor];
            flags.insert(letter.to_string());
            if !valued.contains(&letter) {
                cursor += 1;
                continue;
            }
            let inline: String = chars[cursor + 1..].iter().collect();
            if !inline.is_empty() {
                values.insert(letter.to_string(), inline);
            } else {
                index += 1;
                advanced = true;
                values.insert(
                    letter.to_string(),
                    rest.get(index).cloned().unwrap_or_default(),
                );
            }
            break;
        }
        index += 1;
        let _ = advanced;
    }
    ParsedOptions {
        flags,
        values,
        operands,
    }
}

/// Split `name=value`; a long flag without `=` has no value.
fn split_long(text: &str) -> (String, Option<String>) {
    match text.find('=') {
        Some(separator) => (
            text[..separator].to_string(),
            Some(text[separator + 1..].to_string()),
        ),
        None => (text.to_string(), None),
    }
}

/// Read a numeric flag value; `fallback` when the flag is absent or unparsable.
pub fn number_option(options: &ParsedOptions, flag: &str, fallback: usize) -> usize {
    let Some(raw) = options.values.get(flag) else {
        return fallback;
    };
    parse_int_or(raw, fallback)
}

fn parse_int_or(text: &str, fallback: usize) -> usize {
    // Number.parseInt: leading whitespace/sign, then a digit run.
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
        return fallback;
    }
    match digits.parse::<i64>() {
        // A negative count behaves like the oracle's `slice(0, negative)`,
        // which is an empty slice for `head`; the `usize` cast clamps it there.
        Ok(value) if value >= 0 => value as usize,
        Ok(_) => 0,
        Err(_) => fallback,
    }
}

/// Split text into lines for the line-oriented utilities: the lines without
/// the trailing empty line a final newline creates.
pub fn to_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = text.split('\n').map(|line| line.to_string()).collect();
    if lines.last().is_some_and(|last| last.is_empty()) {
        lines.pop();
    }
    lines
}
