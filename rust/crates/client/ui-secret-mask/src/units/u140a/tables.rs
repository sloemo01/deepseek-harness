//! Lookup tables derived from the credential formats, built once on first use.
//!
//! Ported from `packages/client/ui-secret-mask/src/client/format-tables.ts`.

use std::sync::OnceLock;

use super::formats::{
    ALNUM, ALNUM_DASH, CREDENTIAL_FORMATS, KEY, LABEL, LOWER, PASSWORD, SCHEME, UPPER_ALNUM, USER,
    WORD,
};

/// Tables indexed by format position in `CREDENTIAL_FORMATS`, by ASCII code
/// unit, or by a literal's last two code units.
pub struct FormatTables {
    /// Class bits per ASCII code unit.
    pub classes: [u16; 128],
    pub literals: Vec<&'static str>,
    pub literal_length: Vec<usize>,
    pub literal_kind: Vec<u8>,
    pub literal_shape: Vec<u8>,
    pub literal_run: Vec<u16>,
    pub literal_min: Vec<usize>,
    pub literal_max: Vec<usize>,
    /// Length of the longest proper suffix of each literal that begins a
    /// literal. The scan resumes there, so a key block whose first dash ends
    /// `sk-` is still seen.
    pub literal_overlap: Vec<usize>,
    /// Literal-only alternation of every literal, grouped by shared leading
    /// characters; no quantifier.
    pub prefix_source: String,
    /// Per key `code[-2] * 128 + code[-1]`: the literal with that ending plus
    /// one, or -1 where several share it.
    pub ending: Vec<i8>,
    /// Literals sharing an ending, by the same key.
    pub shared_endings: Vec<Option<Vec<usize>>>,
    /// Literal indexes grouped by first ASCII byte; the native scan uses this
    /// in place of the JavaScript alternation regex, with identical semantics
    /// because at most one literal can match at any position.
    pub by_first_byte: Vec<Vec<usize>>,
}

/// The tables for `CREDENTIAL_FORMATS`; the first call builds them.
pub fn format_tables() -> &'static FormatTables {
    static TABLES: OnceLock<FormatTables> = OnceLock::new();
    TABLES.get_or_init(build_tables)
}

fn build_tables() -> FormatTables {
    let formats = CREDENTIAL_FORMATS;
    let literals: Vec<&'static str> = formats.iter().map(|f| f.literal).collect();
    let (ending, shared_endings) = ending_tables(&literals);
    let mut by_first_byte: Vec<Vec<usize>> = vec![Vec::new(); 128];
    for (index, literal) in literals.iter().enumerate() {
        by_first_byte[literal.as_bytes()[0] as usize].push(index);
    }
    FormatTables {
        classes: char_classes(),
        literal_length: literals.iter().map(|l| l.len()).collect(),
        literal_kind: formats.iter().map(|f| f.kind).collect(),
        literal_shape: formats.iter().map(|f| f.shape).collect(),
        literal_run: formats.iter().map(|f| f.run).collect(),
        literal_min: formats.iter().map(|f| f.min).collect(),
        literal_max: formats.iter().map(|f| f.max).collect(),
        literal_overlap: literals.iter().map(|l| overlap(l, &literals)).collect(),
        prefix_source: alternation(&literals),
        ending,
        shared_endings,
        literals,
        by_first_byte,
    }
}

fn char_classes() -> [u16; 128] {
    let mut classes = [0u16; 128];
    for (code, entry) in classes.iter_mut().enumerate() {
        let upper = (65..=90).contains(&code);
        let lower = (97..=122).contains(&code);
        let digit = (48..=57).contains(&code);
        let alnum = upper || lower || digit;
        let authority = !((9..=13).contains(&code)
            || code == 32
            || code == 47
            || code == 64
            || code == 63
            || code == 35);
        *entry = (if alnum || code == 95 || code == 45 {
            KEY
        } else {
            0
        }) | (if alnum { ALNUM } else { 0 })
            | (if alnum || code == 95 { WORD } else { 0 })
            | (if alnum || code == 45 { ALNUM_DASH } else { 0 })
            | (if upper || digit { UPPER_ALNUM } else { 0 })
            | (if upper || digit || code == 32 {
                LABEL
            } else {
                0
            })
            | (if lower || digit || code == 43 || code == 46 || code == 45 {
                SCHEME
            } else {
                0
            })
            | (if lower { LOWER } else { 0 })
            | (if authority && code != 58 { USER } else { 0 })
            | (if authority { PASSWORD } else { 0 });
    }
    classes
}

fn overlap(literal: &str, literals: &[&str]) -> usize {
    for size in (1..literal.len()).rev() {
        let suffix = &literal[literal.len() - size..];
        if literals.iter().any(|other| other.starts_with(suffix)) {
            return size;
        }
    }
    0
}

fn ending_tables(literals: &[&str]) -> (Vec<i8>, Vec<Option<Vec<usize>>>) {
    let mut ending = vec![0i8; 128 * 128];
    let mut shared_endings: Vec<Option<Vec<usize>>> = Vec::new();
    shared_endings.resize_with(128 * 128, || None);
    for (index, literal) in literals.iter().enumerate() {
        let bytes = literal.as_bytes();
        let key = bytes[bytes.len() - 2] as usize * 128 + bytes[bytes.len() - 1] as usize;
        let existing = ending[key];
        if existing == 0 {
            ending[key] = index as i8 + 1;
            continue;
        }
        if existing > 0 {
            shared_endings[key] = Some(vec![existing as usize - 1]);
            ending[key] = -1;
        }
        shared_endings[key]
            .as_mut()
            .expect("shared ending list")
            .push(index);
    }
    (ending, shared_endings)
}

fn escape(literal: &str) -> String {
    let mut out = String::with_capacity(literal.len());
    for ch in literal.chars() {
        if matches!(
            ch,
            '.' | '*'
                | '+'
                | '?'
                | '^'
                | '$'
                | '{'
                | '}'
                | '('
                | ')'
                | '|'
                | '['
                | ']'
                | '\\'
                | '/'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Literal alternatives grouped by shared leading characters; groups only
/// factor literals and add no quantifier.
fn alternation(literals: &[&str]) -> String {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for literal in literals {
        let head = &literal[..1];
        let tail = &literal[1..];
        if let Some(group) = groups.iter_mut().find(|(h, _)| h == head) {
            group.1.push(tail.to_string());
        } else {
            groups.push((head.to_string(), vec![tail.to_string()]));
        }
    }
    groups
        .iter()
        .map(|(head, tails)| {
            if tails.len() == 1 {
                escape(&format!("{}{}", head, tails.join("")))
            } else {
                let inner: Vec<&str> = tails.iter().map(String::as_str).collect();
                format!("{}(?:{})", escape(head), alternation(&inner))
            }
        })
        .collect::<Vec<_>>()
        .join("|")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_source_groups_literals_without_quantifiers() {
        let source = format_tables().prefix_source.clone();
        // Strip escapes and group markers as the TypeScript test does.
        let mut literals = String::new();
        let mut chars = source.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                chars.next();
                continue;
            }
            literals.push(ch);
        }
        let literals = literals.replace("(?:", "").replace(')', "");
        assert!(literals.split('|').count() > 20);
        assert!(!literals.chars().any(|c| "*+?{}()[].^$".contains(c)));
    }

    #[test]
    fn overlap_lengths_resume_inside_shared_prefixes() {
        let tables = format_tables();
        // `sk-` ends with a dash that can be the first dash of `-----BEGIN `,
        // so the scan resumes one character inside the match.
        let sk = tables.literals.iter().position(|l| *l == "sk-").unwrap();
        assert_eq!(tables.literal_overlap[sk], 1);
        for (index, literal) in tables.literals.iter().enumerate() {
            let size = tables.literal_overlap[index];
            assert!(size < literal.len());
            if size > 0 {
                let suffix = &literal[literal.len() - size..];
                assert!(
                    tables
                        .literals
                        .iter()
                        .any(|other| other.starts_with(suffix))
                );
            }
        }
    }

    #[test]
    fn ending_tables_resolve_every_literal() {
        let tables = format_tables();
        for (index, literal) in tables.literals.iter().enumerate() {
            let bytes = literal.as_bytes();
            let key = bytes[bytes.len() - 2] as usize * 128 + bytes[bytes.len() - 1] as usize;
            let entry = tables.ending[key];
            if entry > 0 {
                assert_eq!(entry as usize - 1, index);
            } else {
                assert_eq!(entry, -1);
                assert!(
                    tables.shared_endings[key]
                        .as_ref()
                        .unwrap()
                        .contains(&index)
                );
            }
        }
    }
}
