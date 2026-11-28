//! JavaScript reachability scanning and narrow ES-module lowering.

use std::collections::BTreeSet;

use dsh_experimental_webworker_runtime::units::u052a::image_layout::{
    LOWERING_VERSION, WRAPPER_PARAMS,
};

pub type ImageFiles = std::collections::BTreeMap<String, Vec<u8>>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TransformOutcome {
    pub visited_entries: usize,
    pub rewritten_entries: usize,
    pub unsupported_entries: Vec<String>,
}

/// Extract literal static dependencies without evaluating JavaScript. Strings and comments
/// are skipped, so commented-out require calls do not keep files alive.
pub fn scan_module_requests(source: &str) -> BTreeSet<String> {
    let bytes = source.as_bytes();
    let mut out = BTreeSet::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\'' | b'"' | b'`' => {
                index = skip_string(bytes, index);
                continue;
            }
            b'/' if index + 1 < bytes.len() && bytes[index + 1] == b'/' => {
                index += 2;
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
                continue;
            }
            b'/' if index + 1 < bytes.len() && bytes[index + 1] == b'*' => {
                index += 2;
                while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/')
                {
                    index += 1;
                }
                index = (index + 2).min(bytes.len());
                continue;
            }
            _ => {}
        }
        for token in ["require", "import"] {
            if bytes[index..].starts_with(token.as_bytes()) && boundary(bytes, index, token.len()) {
                let mut at = index + token.len();
                while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                    at += 1;
                }
                if token == "import" {
                    // `import('x')` is accepted; a static `import ... from 'x'` is found by
                    // looking ahead to its literal clause without parsing bindings.
                    if at < bytes.len() && bytes[at] == b'(' {
                        if let Some((value, end)) = literal_after_paren(bytes, at) {
                            out.insert(value);
                            index = end;
                        }
                        break;
                    }
                    let line_end = bytes[index..]
                        .iter()
                        .position(|byte| *byte == b'\n')
                        .map_or(bytes.len(), |at| index + at);
                    let line = &source[index..line_end];
                    if let Some(pos) = line.rfind(" from ").or_else(|| line.rfind(" from\t")) {
                        let tail = line[pos + 6..].trim_start();
                        if let Some(value) = leading_literal(tail) {
                            out.insert(value);
                        }
                    }
                    break;
                }
                if at < bytes.len() && bytes[at] == b'(' {
                    if let Some((value, end)) = literal_after_paren(bytes, at) {
                        out.insert(value);
                        index = end;
                    }
                }
                break;
            }
        }
        index += 1;
    }
    // `export ... from 'x'` is also a dependency edge.
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("export ") {
            if let Some(pos) = trimmed.rfind(" from ") {
                if let Some(value) = leading_literal(trimmed[pos + 6..].trim_start()) {
                    out.insert(value);
                }
            }
        }
    }
    out
}

fn boundary(bytes: &[u8], index: usize, len: usize) -> bool {
    let before = index == 0
        || !(bytes[index - 1].is_ascii_alphanumeric()
            || bytes[index - 1] == b'_'
            || bytes[index - 1] == b'$');
    let after_at = index + len;
    let after = after_at >= bytes.len()
        || !(bytes[after_at].is_ascii_alphanumeric()
            || bytes[after_at] == b'_'
            || bytes[after_at] == b'$');
    before && after
}

fn skip_string(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut index = start + 1;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index += 2;
            continue;
        }
        if bytes[index] == quote {
            return index + 1;
        }
        index += 1;
    }
    index
}

fn leading_literal(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !matches!(bytes[0], b'\'' | b'"') {
        return None;
    }
    let end = skip_string(bytes, 0);
    if end <= 1 {
        return None;
    }
    Some(text[1..end - 1].replace("\\'", "'").replace("\\\"", "\""))
}

fn literal_after_paren(bytes: &[u8], open: usize) -> Option<(String, usize)> {
    let mut at = open + 1;
    while at < bytes.len() && bytes[at].is_ascii_whitespace() {
        at += 1;
    }
    if at >= bytes.len() || !matches!(bytes[at], b'\'' | b'"') {
        return None;
    }
    let end = skip_string(bytes, at);
    if end <= at + 1 {
        return None;
    }
    Some((
        String::from_utf8_lossy(&bytes[at + 1..end - 1]).into_owned(),
        end,
    ))
}

fn convert_export_line(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    if let Some(rest) = trimmed.strip_prefix("export default ") {
        return Some(format!("{indent}module.exports.default = {rest}"));
    }
    if let Some(rest) = trimmed.strip_prefix("export const ") {
        let name = rest.split([' ', '=']).next().unwrap_or("").trim();
        return Some(format!(
            "{indent}const {};\nexports.{name} = {name};",
            rest.trim_end().trim_end_matches(';')
        ));
    }
    if let Some(rest) = trimmed.strip_prefix("export function ") {
        let name = rest.split('(').next().unwrap_or("").trim();
        return Some(
            format!("{indent}function {}", rest.trim_end())
                .replace(';', &format!(";\nexports.{name} = {name};")),
        );
    }
    if let Some(rest) = trimmed.strip_prefix("export class ") {
        let name = rest.split([' ', '{']).next().unwrap_or("").trim();
        return Some(
            format!("{indent}class {}", rest.trim_end())
                .replace(';', &format!(";\nexports.{name} = {name};")),
        );
    }
    if let Some(rest) = trimmed.strip_prefix("export {") {
        if let Some(end) = rest.find('}') {
            let mut lines = vec![];
            for part in rest[1..end].split(',') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                if let Some((local, exported)) = part.split_once(" as ") {
                    lines.push(format!("exports.{} = {};", exported.trim(), local.trim()));
                } else {
                    lines.push(format!("exports.{part} = {part};"));
                }
            }
            return Some(format!("{indent}{}", lines.join("\n")));
        }
    }
    None
}

/// Lower the practical ES module forms emitted by this repository's build into the
/// wrapper contract. Full JavaScript grammar is deliberately not re-implemented; input
/// forms outside the supported subset are left unchanged and reported as unsupported.
pub fn lower_module_source(path: &str, source: &str) -> (String, bool, bool) {
    let mut lines = vec![];
    let mut rewritten = false;
    let mut unsupported = false;
    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("import ") {
            let converted = if let Some(pos) = trimmed.rfind(" from ") {
                let specifier = leading_literal(trimmed[pos + 6..].trim_start());
                let clause = trimmed[6..pos].trim();
                match specifier {
                    Some(specifier) if clause.starts_with('{') && clause.ends_with('}') => {
                        let mut out = vec![format!("const __imported = require({specifier:?});")];
                        for part in clause[1..clause.len() - 1].split(',') {
                            let part = part.trim();
                            if part.is_empty() {
                                continue;
                            }
                            if let Some((imported, local)) = part.split_once(" as ") {
                                out.push(format!(
                                    "const {} = __imported[{:?}];",
                                    local.trim(),
                                    imported.trim()
                                ));
                            } else {
                                out.push(format!("const {part} = __imported[{part:?}];"));
                            }
                        }
                        Some(out.join("\n"))
                    }
                    Some(specifier) if clause.starts_with("* as ") => Some(format!(
                        "const {} = require({specifier:?});",
                        clause[5..].trim()
                    )),
                    Some(specifier) if !clause.contains('{') && !clause.is_empty() => {
                        Some(format!(
                            "const {clause} = require({specifier:?}).default ?? require({specifier:?});"
                        ))
                    }
                    _ => None,
                }
            } else if let Some(specifier) = leading_literal(trimmed[6..].trim_start()) {
                Some(format!("require({specifier:?});"))
            } else {
                None
            };
            if let Some(converted) = converted {
                lines.push(converted);
                rewritten = true;
            } else {
                lines.push(line.into());
                unsupported = true;
            }
            continue;
        }
        if let Some(converted) = convert_export_line(line) {
            lines.push(converted);
            rewritten = true;
        } else {
            if trimmed.starts_with("export ") {
                unsupported = true;
            }
            lines.push(line.into());
        }
    }
    if !rewritten {
        return (source.into(), false, false);
    }
    let params = WRAPPER_PARAMS.join(",");
    let body = lines.join("\n");
    (
        format!("// webworker lowering: {path}\n(function({params}) {{\n{body}\n}})"),
        true,
        unsupported,
    )
}

pub fn transform_outcome(
    files: &ImageFiles,
    rewritten: usize,
    unsupported: Vec<String>,
) -> TransformOutcome {
    TransformOutcome {
        visited_entries: files
            .keys()
            .filter(|path| {
                path.ends_with(".js") || path.ends_with(".mjs") || path.ends_with(".cjs")
            })
            .count(),
        rewritten_entries: rewritten,
        unsupported_entries: unsupported,
    }
}

pub const fn lowering_contract() -> &'static str {
    LOWERING_VERSION
}
