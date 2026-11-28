//! Row ordering and fuzzy search semantics used by the shortcut reference.
//!
//! This is a self-contained port of the `TextSearchIndex` behavior consumed by
//! the TypeScript component. The migration workspace lockfile cannot gain a new
//! dependency edge from this isolated crate, so the needed fuzzy-key subset is
//! implemented here without exposing a general search API.

use std::cmp::Ordering;

use super::{Row, row_sort_key};

const FUZZY_PREFIX: f64 = 4.0;
const FUZZY_SUBSTRING: f64 = 3.0;
const FUZZY_SUBSEQUENCE: f64 = 2.0;

fn is_unspaced(c: char) -> bool {
    matches!(c,
        '\u{4e00}'..='\u{9fff}'
        | '\u{3400}'..='\u{4dbf}'
        | '\u{f900}'..='\u{faff}'
        | '\u{3040}'..='\u{309f}'
        | '\u{30a0}'..='\u{30ff}'
        | '\u{ac00}'..='\u{d7af}'
        | '\u{1100}'..='\u{11ff}'
    )
}

fn word_start(text: &str, index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let char = text[index..].chars().next().unwrap();
    let previous = text[..index].chars().next_back().unwrap();
    !previous.is_alphanumeric()
        || is_unspaced(char)
        || (char.is_uppercase() && previous.is_lowercase())
}

fn unstroke(c: char) -> char {
    match c {
        'ø' => 'o',
        'Ø' => 'O',
        'ł' => 'l',
        'Ł' => 'L',
        'đ' | 'ð' => 'd',
        'Đ' | 'Ð' => 'D',
        'ı' => 'i',
        'ħ' => 'h',
        'Ħ' => 'H',
        'ŧ' => 't',
        'Ŧ' => 'T',
        other => other,
    }
}

fn compatibility_char(c: char) -> char {
    match c {
        // Fullwidth ASCII variants fold to their ASCII counterparts. This is
        // the product-relevant NFKC subset; arbitrary compatibility expansion
        // requires the unicode-normalization crate, which this isolated unit
        // cannot add without a shared lockfile edit.
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        '\u{3000}' => ' ',
        other => other,
    }
}

fn strip(value: &str) -> String {
    value
        .chars()
        .map(compatibility_char)
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .map(unstroke)
        .collect()
}

fn fold(value: &str) -> String {
    strip(value).to_lowercase()
}

#[derive(Clone)]
struct PreparedName {
    stripped: String,
    folded: String,
}

impl PreparedName {
    fn new(value: &str) -> Self {
        let stripped = strip(value);
        Self {
            folded: stripped.to_lowercase(),
            stripped,
        }
    }

    fn starts(&self) -> Vec<usize> {
        let mut starts = Vec::new();
        let mut index = 0;
        for char in self.stripped.chars() {
            if word_start(&self.stripped, index) {
                starts.push(index);
            }
            index += char.len_utf8();
        }
        starts
    }
}

struct Term {
    stripped: String,
    folded: String,
}

fn in_order(term: &str, text: &str) -> bool {
    let mut at = 0;
    for char in term.chars() {
        match text[at..].find(char) {
            Some(position) => at += position + char.len_utf8(),
            None => return false,
        }
    }
    true
}

fn subsequence_score(term: &str, target: &str) -> Option<f64> {
    let term_lower = term.to_lowercase();
    let target_lower = target.to_lowercase();
    let term_chars: Vec<char> = term_lower.chars().collect();
    let target_chars: Vec<char> = target.chars().collect();
    let target_lower_chars: Vec<char> = target_lower.chars().collect();
    if term_chars.is_empty() {
        return None;
    }
    let mut positions = Vec::with_capacity(term_chars.len());
    let mut at = 0usize;
    for char in &term_chars {
        let mut found = None;
        for (index, target_char) in target_lower_chars.iter().enumerate().skip(at) {
            if target_char == char {
                found = Some(index);
                break;
            }
        }
        let position = found?;
        positions.push(position);
        at = position + 1;
    }
    let mut score = 0.0f64;
    let mut run = 0u32;
    let mut previous_position = None;
    for (term_index, &position) in positions.iter().enumerate() {
        let mut char_score = 1.0 / target_chars.len().max(1) as f64;
        if Some(position) == previous_position.map(|p: usize| p + 1) {
            run += 1;
            char_score *= 1.0 + 0.5 * run as f64;
        } else {
            run = 0;
        }
        let byte_index = target_chars[..position]
            .iter()
            .map(|c| c.len_utf8())
            .sum::<usize>();
        if word_start(target, byte_index) {
            char_score *= 2.0;
        }
        if position == 0 && term_index == 0 {
            char_score *= 2.0;
        }
        score += char_score;
        previous_position = Some(position);
    }
    let density = term_chars.len() as f64 / target_chars.len().max(1) as f64;
    Some((score * density).min(0.99).max(f64::MIN_POSITIVE))
}

fn fuzzy_name_score(term: &Term, name: &PreparedName) -> Option<f64> {
    if !in_order(&term.folded, &name.folded) {
        return None;
    }
    let first = term.stripped.chars().next()?.to_lowercase().next()?;
    let mut best = None;
    for start in name.starts() {
        let start_char = name.stripped[start..].chars().next()?;
        if start_char.to_lowercase().next()? != first {
            continue;
        }
        if let Some(score) = subsequence_score(&term.stripped, &name.stripped[start..]) {
            best = Some(best.map_or(score, |b: f64| b.max(score)));
        }
    }
    best
}

fn term_score(term: &Term, names: &[PreparedName]) -> Option<f64> {
    let mut best = None;
    for name in names {
        let score = match name.folded.find(&term.folded) {
            Some(0) => Some(FUZZY_PREFIX),
            Some(_) => Some(FUZZY_SUBSTRING),
            None => fuzzy_name_score(term, name).map(|score| FUZZY_SUBSEQUENCE + score.min(0.99)),
        };
        if let Some(score) = score {
            best = Some(best.map_or(score, |b: f64| b.max(score)));
        }
    }
    best
}

fn compare_ids(left: &str, right: &str) -> Ordering {
    row_sort_key(left).cmp(&row_sort_key(right))
}

/// Return row indexes in the reference's product order when `query` is blank,
/// or in search-relevance order with product order breaking equal scores.
pub(crate) fn search_rows(rows: &[Row], query: &str) -> Vec<usize> {
    let mut ordered: Vec<usize> = (0..rows.len()).collect();
    ordered.sort_by(|left, right| compare_ids(&rows[*left].id, &rows[*right].id));
    let terms: Vec<Term> = query
        .split_whitespace()
        .map(|term| Term {
            stripped: strip(term),
            folded: fold(term),
        })
        .filter(|term| !term.folded.is_empty())
        .collect();
    if terms.is_empty() {
        return ordered;
    }
    let mut ranked = Vec::new();
    for (order, row_index) in ordered.iter().enumerate() {
        let row = &rows[*row_index];
        let compact_keys: String = row
            .keys
            .iter()
            .filter(|key| key.as_str() != "+")
            .cloned()
            .collect();
        let plus_keys: String = row
            .keys
            .iter()
            .filter(|key| key.as_str() != "+")
            .cloned()
            .collect::<Vec<_>>()
            .join("+");
        let mut names = vec![Some(row.label.clone())];
        if row.editable {
            names.extend(row.aliases.iter().cloned().map(Some));
            names.push(Some(plus_keys));
            names.push(Some(compact_keys));
            names.push(row.aria.clone());
            names.push(row.aria.as_ref().map(|aria| aria.replace("Meta", "Cmd")));
        } else {
            names.push(Some(row.id.clone()));
            names.push(Some(row.keys.join(" ")));
        }
        let names: Vec<PreparedName> = names
            .into_iter()
            .flatten()
            .filter(|value| !value.is_empty())
            .map(|value| PreparedName::new(&value))
            .collect();
        let mut score = 0.0;
        let mut matched = true;
        for term in &terms {
            match term_score(term, &names) {
                Some(hit) => score += hit,
                None => {
                    matched = false;
                    break;
                }
            }
        }
        if matched {
            ranked.push((order, *row_index, score));
        }
    }
    ranked.sort_by(|left, right| {
        right
            .2
            .total_cmp(&left.2)
            .then_with(|| left.0.cmp(&right.0))
    });
    ranked.into_iter().map(|(_, index, _)| index).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u142c::Group;

    fn row(id: &str, label: &str, aliases: &[&str], keys: &[&str]) -> Row {
        Row {
            id: id.into(),
            label: label.into(),
            group: Group::Application,
            keys: keys.iter().map(|key| key.to_string()).collect(),
            aliases: aliases.iter().map(|key| key.to_string()).collect(),
            aria: None,
            editable: true,
            modified: false,
            has_binding: !keys.is_empty(),
        }
    }

    #[test]
    fn product_order_breaks_equal_search_scores_and_relevance_wins() {
        let rows = vec![
            row("extension.alpha", "Extension", &["action", "search"], &[]),
            row("session.new", "Alpha", &["action", "s-e-a-r-c-h"], &[]),
            row("shortcuts.open", "Zulu", &["action", "s-e-a-r-c-h"], &[]),
        ];
        let labels = |query: &str| {
            search_rows(&rows, query)
                .into_iter()
                .map(|index| rows[index].label.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(labels("action"), vec!["Zulu", "Alpha", "Extension"]);
        assert_eq!(labels("search"), vec!["Extension", "Zulu", "Alpha"]);
        assert_eq!(labels(""), vec!["Zulu", "Alpha", "Extension"]);
    }

    #[test]
    fn keycap_and_alias_queries_match_without_catalog_ids() {
        let mut row = row(
            "sidebar.left.toggle",
            "Toggle left sidebar",
            &["sidebar", "toggle left sidebar"],
            &["⌘", "B"],
        );
        row.aria = Some("Meta+B".into());
        let rows = vec![row];
        assert_eq!(search_rows(&rows, " sDBr "), [0]);
        assert_eq!(search_rows(&rows, "⌘B"), [0]);
        assert_eq!(search_rows(&rows, "Cmd+B"), [0]);
        assert!(search_rows(&rows, "sidebar.left.toggle").is_empty());
    }
}
