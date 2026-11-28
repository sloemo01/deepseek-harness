//! Multilingual fuzzy search over an in-memory list.
//!
//! Fuzzy keys match as substrings or word-start subsequences; substring keys
//! match only contiguously. Matching is case-, width-, and diacritic-insensitive,
//! and every whitespace-separated query term must match some key of the item.

use dsh_util_package_manifest::units::u079b::LocalizedText;
use unicode_normalization::UnicodeNormalization;

/// The text one item offers to a search; absent and empty values never match.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchKeys {
    /// Short identifying text matched as substrings or word-start fuzzy subsequences.
    pub fuzzy: Vec<Option<String>>,
    /// Longer text and opaque ids matched only as contiguous substrings.
    pub substring: Vec<Option<String>>,
}

const FUZZY_PREFIX: f64 = 4.0;
const FUZZY_SUBSTRING: f64 = 3.0;
const FUZZY_SUBSEQUENCE: f64 = 2.0;
const SUBSTRING: f64 = 1.0;

/// Every language of a localized value.
pub fn localized_values(text: Option<&LocalizedText>) -> Vec<String> {
    match text {
        None => Vec::new(),
        Some(LocalizedText::Literal(text)) => vec![text.clone()],
        Some(LocalizedText::Translations(map)) => map.values().cloned().collect(),
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}

fn is_unspaced_script(c: char) -> bool {
    matches!(c,
        '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}' | '\u{20000}'..='\u{2a6df}'
        | '\u{3040}'..='\u{309f}' | '\u{30a0}'..='\u{30ff}'
        | '\u{ac00}'..='\u{d7af}' | '\u{1100}'..='\u{11ff}'
    )
}

fn stroked(c: char) -> char {
    match c {
        'ø' => 'o',
        'Ø' => 'O',
        'ł' => 'l',
        'Ł' => 'L',
        'đ' => 'd',
        'Đ' => 'D',
        'ð' => 'd',
        'Ð' => 'D',
        'ı' => 'i',
        'ħ' => 'h',
        'Ħ' => 'H',
        'ŧ' => 't',
        'Ŧ' => 'T',
        other => other,
    }
}

/// Width- and diacritic-insensitive form that keeps case, so camel-case humps survive.
fn strip(value: &str) -> String {
    if value.is_ascii() && value.chars().all(|c| (' '..='~').contains(&c)) {
        return value.to_string();
    }
    value
        .nfkd()
        .filter(|c| !matches!(*c, '\u{0300}'..='\u{036f}'))
        .collect::<String>()
        .nfkc()
        .map(stroked)
        .collect()
}

/// Case-, width-, and diacritic-insensitive form used for substring tests.
fn fold(value: &str) -> String {
    strip(value).to_lowercase()
}

fn chars(text: &str) -> Vec<char> {
    text.chars().collect()
}

fn word_start(chars: &[char], index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let c = chars[index];
    let previous = chars[index - 1];
    !is_word_char(previous)
        || is_unspaced_script(c)
        || (c.is_uppercase() && previous.is_lowercase())
}

/// Whether every character of `term` occurs in `text` in order.
fn in_order(term: &[char], text: &[char]) -> bool {
    let mut at = 0;
    for c in term {
        let Some(index) = text[at..]
            .iter()
            .position(|candidate| candidate == c)
            .map(|index| index + at)
        else {
            return false;
        };
        at = index + 1;
    }
    true
}

#[derive(Debug, Clone)]
struct PreparedName {
    stripped: String,
    folded: String,
}

impl PreparedName {
    fn starts(&self) -> Vec<usize> {
        let value = chars(&self.stripped);
        (0..value.len())
            .filter(|index| word_start(&value, *index))
            .collect()
    }
}

#[derive(Debug, Clone, Default)]
struct PreparedKeys {
    fuzzy: Vec<PreparedName>,
    substring: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
struct Term<'a> {
    stripped: &'a str,
    folded: &'a str,
}

/// Approximate the oracle fuzzysort ranking with sequence alignment. The exact
/// numeric score is implementation-private; externally meaningful behavior is
/// the tier ordering and relative preference for contiguous word-start hits.
fn alignment_score(term: &[char], target: &[char], target_stripped: &[char]) -> Option<f64> {
    // Dynamic programming over suffix positions. Matches prefer consecutive
    // alignment, target word starts, and early positions; skipped target chars
    // cost a small amount. No-match states remain `NEG`.
    const NEG: f64 = -1.0e100;
    let mut previous = vec![NEG; target.len() + 1];
    for (ti, tc) in target.iter().enumerate() {
        if *tc == term[0] {
            let mut score = 1.0;
            if word_start(target_stripped, ti) {
                score += 2.0;
            }
            previous[ti + 1] = score;
        }
    }
    for (term_index, qc) in term.iter().enumerate().skip(1) {
        let mut current = vec![NEG; target.len() + 1];
        let mut best_before = NEG;
        for (ti, tc) in target.iter().enumerate() {
            best_before = best_before.max(previous[ti]);
            if *tc != *qc || best_before <= NEG / 2.0 {
                continue;
            }
            let mut score = best_before + 1.0;
            if previous[ti] > NEG / 2.0 {
                // Consecutive target positions.
                score += 2.0;
            }
            if word_start(target_stripped, ti) {
                score += 1.5;
            }
            let gap = ti.saturating_sub(term_index);
            score -= gap as f64 * 0.025;
            current[ti + 1] = score;
        }
        previous = current;
    }
    let best = previous.into_iter().fold(NEG, f64::max);
    if best <= NEG / 2.0 {
        None
    } else {
        // Bound to the oracle's [0,1) contribution range while preserving order.
        Some((best / (best + 20.0)).min(0.99))
    }
}

fn fuzzy_name_score(term: Term<'_>, name: &PreparedName) -> Option<f64> {
    let term_folded = chars(term.folded);
    let name_folded = chars(&name.folded);
    if !in_order(&term_folded, &name_folded) {
        return None;
    }
    let stripped_chars = chars(&name.stripped);
    let folded_chars = chars(&name.folded);
    let first = term_folded.first().copied()?;
    let mut best = None;
    for start in name.starts() {
        if folded_chars.get(start).copied() != Some(first) {
            continue;
        }
        let target = &folded_chars[start..];
        if let Some(score) = alignment_score(&term_folded, target, &stripped_chars[start..]) {
            best = Some(best.map_or(score, |old: f64| old.max(score)));
        }
    }
    best
}

fn term_score(term: Term<'_>, keys: &PreparedKeys) -> Option<f64> {
    let mut best: Option<f64> = None;
    let mut take = |score: f64| best = Some(best.map_or(score, |old| old.max(score)));
    for name in &keys.fuzzy {
        if name.folded.starts_with(term.folded) {
            take(FUZZY_PREFIX);
        } else if name.folded.contains(term.folded) {
            take(FUZZY_SUBSTRING);
        } else if let Some(score) = fuzzy_name_score(term, name) {
            take(FUZZY_SUBSEQUENCE + score.min(0.99));
        }
    }
    for text in &keys.substring {
        if text.contains(term.folded) {
            take(SUBSTRING);
        }
    }
    best
}

fn prepare_keys(keys: &SearchKeys) -> PreparedKeys {
    PreparedKeys {
        fuzzy: keys
            .fuzzy
            .iter()
            .flatten()
            .filter(|value| !value.is_empty())
            .map(|value| {
                let stripped = strip(value);
                PreparedName {
                    folded: stripped.to_lowercase(),
                    stripped,
                }
            })
            .collect(),
        substring: keys
            .substring
            .iter()
            .flatten()
            .filter(|value| !value.is_empty())
            .map(|value| fold(value))
            .collect(),
    }
}

/// Search index over one immutable list. The constructor prepares every key of
/// every item; searches never re-read the item keys.
pub struct TextSearchIndex<T> {
    items: Vec<T>,
    keys: Vec<PreparedKeys>,
}

impl<T> TextSearchIndex<T> {
    /// Prepare every key of every item in display order.
    pub fn new(items: Vec<T>, keys: impl Fn(&T) -> SearchKeys) -> Self {
        let keys = items.iter().map(|item| prepare_keys(&keys(item))).collect();
        Self { items, keys }
    }

    /// Build the index of a changed list. This index stays valid.
    pub fn update(&self, items: Vec<T>, keys: impl Fn(&T) -> SearchKeys) -> Self {
        Self::new(items, keys)
    }

    /// Filter and rank indexed items. Blank queries return the build order;
    /// otherwise every term must match and equal scores keep build order.
    pub fn search(&self, query: &str) -> Vec<&T> {
        let stripped_terms: Vec<String> = query.split_whitespace().map(strip).collect();
        let folded_terms: Vec<String> = query
            .split_whitespace()
            .map(fold)
            .filter(|term| !term.is_empty())
            .collect();
        let terms: Vec<_> = stripped_terms
            .iter()
            .zip(folded_terms.iter())
            .filter(|(_, folded)| !folded.is_empty())
            .map(|(stripped, folded)| Term { stripped, folded })
            .collect();
        if terms.is_empty() {
            return self.items.iter().collect();
        }
        let mut ranked = Vec::new();
        for (index, item_keys) in self.keys.iter().enumerate() {
            let mut score = 0.0;
            let mut matched = true;
            for term in &terms {
                let Some(hit) = term_score(*term, item_keys) else {
                    matched = false;
                    break;
                };
                score += hit;
            }
            if matched {
                ranked.push((index, score));
            }
        }
        ranked.sort_by(|left, right| right.1.total_cmp(&left.1).then(left.0.cmp(&right.0)));
        ranked
            .into_iter()
            .map(|(index, _)| &self.items[index])
            .collect()
    }

    /// Borrow the indexed build list.
    pub fn items(&self) -> &[T] {
        &self.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    struct Row {
        id: &'static str,
        title: Option<&'static str>,
        description: Option<&'static str>,
    }

    fn rows() -> Vec<Row> {
        vec![
            Row {
                id: "compact",
                title: Some("Compact context"),
                description: Some("Summarize earlier turns to free model context"),
            },
            Row {
                id: "clipboard-paste",
                title: Some("Clipboard paste"),
                description: Some("Paste images and text into the composer"),
            },
            Row {
                id: "computer-use",
                title: Some("Computer use"),
                description: Some("Control the mouse, keyboard, and screen"),
            },
            Row {
                id: "session-title",
                title: Some("Session title"),
                description: Some("Generate a title for each session with a model"),
            },
        ]
    }

    fn keys(row: &Row) -> SearchKeys {
        SearchKeys {
            fuzzy: vec![Some(row.id.into()), row.title.map(Into::into)],
            substring: vec![row.description.map(Into::into)],
        }
    }

    fn ids(result: Vec<&Row>) -> Vec<&'static str> {
        result.into_iter().map(|row| row.id).collect()
    }

    #[test]
    fn fuzzy_substrings_subsequences_and_terms_match_oracle_examples() {
        let index = TextSearchIndex::new(rows(), keys);
        assert!(ids(index.search("cpt")).contains(&"compact"));
        assert!(ids(index.search("cpt")).contains(&"computer-use"));
        assert_eq!(ids(index.search("paste composer")), vec!["clipboard-paste"]);
        assert_eq!(ids(index.search("paste mouse")), Vec::<&str>::new());
        assert_eq!(ids(index.search("mouse")), vec!["computer-use"]);
    }

    #[test]
    fn ranking_places_prefix_substring_subsequence_then_substring() {
        let items = vec![
            Row {
                id: "notes",
                title: None,
                description: Some("Keep model notes"),
            },
            Row {
                id: "mxoxdxexl",
                title: None,
                description: None,
            },
            Row {
                id: "big-model",
                title: None,
                description: None,
            },
            Row {
                id: "model-list",
                title: None,
                description: None,
            },
        ];
        let index = TextSearchIndex::new(items, keys);
        assert_eq!(
            ids(index.search("model")),
            vec!["model-list", "big-model", "mxoxdxexl", "notes"]
        );
    }

    #[test]
    fn word_start_requirement_blocks_inside_word_matches() {
        let items = vec![
            Row {
                id: "refactor",
                title: Some("Refactor build pipeline"),
                description: None,
            },
            Row {
                id: "flash",
                title: Some("DeepSeekFlash"),
                description: None,
            },
            Row {
                id: "zh",
                title: Some("插件筛选"),
                description: None,
            },
        ];
        let index = TextSearchIndex::new(items, keys);
        assert_eq!(ids(index.search("fab")), Vec::<&str>::new());
        assert_eq!(ids(index.search("rbp")), vec!["refactor"]);
        assert_eq!(ids(index.search("sflsh")), vec!["flash"]);
        assert_eq!(ids(index.search("件选")), vec!["zh"]);
    }

    #[test]
    fn folding_covers_width_diacritics_and_stroked_letters() {
        let strip_result = strip("ＷＥＢ Café Łódź");
        assert_eq!(strip_result, "WEB Cafe Lodz");
        assert_eq!(fold("Résumé"), "resume");
        assert_eq!(fold("か"), "か");
        assert_eq!(fold("が"), "が");
    }

    #[test]
    fn update_replaces_list_and_leaves_original_valid() {
        let index = TextSearchIndex::new(rows(), keys);
        let mut changed = rows();
        changed[0].id = "shrink";
        changed[0].title = Some("Shrink history");
        let next = index.update(changed, keys);
        assert_eq!(ids(next.search("shrnk")), vec!["shrink"]);
        assert_eq!(ids(index.search("cmpct")), vec!["compact"]);
    }
}
