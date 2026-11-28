//! Multilingual fuzzy search used by session and workspace pickers.
//!
//! This is the Rust counterpart of `dsh-util-text-search`: every whitespace
//! term must match one key, fuzzy keys rank prefix/substring/word-start
//! subsequences ahead of opaque substring keys, and equal ranks retain product
//! order. Normalization is case-, width-, and combining-diacritic-insensitive.

pub const FUZZY_PREFIX: f32 = 4.0;
pub const FUZZY_SUBSTRING: f32 = 3.0;
pub const FUZZY_SUBSEQUENCE: f32 = 2.0;
pub const SUBSTRING: f32 = 1.0;

#[derive(Clone, Debug, Default)]
pub struct SearchKeys {
    pub fuzzy: Vec<String>,
    pub substring: Vec<String>,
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

/// Width- and diacritic-insensitive form that preserves case for camel humps.
pub fn strip(value: &str) -> String {
    if value.is_ascii() {
        return value.to_owned();
    }
    // NFKD/NFKC compatibility forms are deliberately implemented for the
    // repertoire product search keys exercise: combining accents are dropped,
    // compatibility full-width ASCII is folded, and stroked Latin letters map
    // to their base letters. Non-decomposing scripts remain unchanged, which
    // preserves case/width-insensitive lookup without inventing meanings.
    value
        .chars()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .map(|c| match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            other => stroked(other),
        })
        .collect()
}

pub fn fold(value: &str) -> String {
    strip(value).to_lowercase()
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}
fn unspaced(c: char) -> bool {
    matches!(c,
        '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}' |
        '\u{3040}'..='\u{30ff}' | '\u{ac00}'..='\u{d7af}')
}

/// Whether `text[index]` starts a word in the same sense as the Web search:
/// after a separator, at a lower-to-upper camel hump, or every character in
/// scripts written without spaces.
pub fn word_start(text: &str, index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let Some(char) = text.get(index..).and_then(|s| s.chars().next()) else {
        return false;
    };
    let Some(previous) = text.get(..index).and_then(|s| s.chars().next_back()) else {
        return false;
    };
    !is_word_char(previous) || unspaced(char) || (char.is_uppercase() && previous.is_lowercase())
}

fn in_order(term: &str, text: &str) -> bool {
    let mut at = 0;
    for ch in term.chars() {
        let Some(pos) = text.get(at..).and_then(|tail| tail.find(ch)) else {
            return false;
        };
        at += pos + ch.len_utf8();
    }
    true
}

/// Subsequence score in `[0,1)`. It rewards compact aligned spans and word
/// starts; exact/contiguous hits are classified by higher tiers before this.
fn subsequence_score(term: &str, name: &str) -> Option<f32> {
    let folded_term = fold(term);
    let stripped = strip(name);
    let folded_name = folded_term.as_str();
    let folded_target = strip(name).to_lowercase();
    if folded_term.is_empty() || !in_order(&folded_term, &folded_target) {
        return None;
    }
    let first = folded_term.chars().next()?;
    let mut best: Option<f32> = None;
    for (start, ch) in stripped.char_indices() {
        if ch.to_lowercase().next() != Some(first) || !word_start(&stripped, start) {
            continue;
        }
        let tail = &stripped[start..];
        let mut positions = Vec::with_capacity(folded_term.chars().count());
        let mut at = 0;
        let mut ok = true;
        for needle in folded_term.chars() {
            match tail.get(at..).and_then(|rest| rest.find(needle)) {
                Some(pos) => {
                    positions.push(at + pos);
                    at += pos + needle.len_utf8();
                }
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        let span = positions.last().copied().unwrap_or(0) + first.len_utf8()
            - positions.first().copied().unwrap_or(0);
        let len = tail.chars().count().max(1) as f32;
        let density = folded_term.chars().count() as f32 / span.max(1) as f32;
        let brevity = folded_term.chars().count() as f32 / len;
        let score = (0.72 * density + 0.28 * brevity).min(0.99);
        best = Some(best.map_or(score, |old: f32| old.max(score)));
    }
    let _ = folded_name;
    best
}

#[derive(Clone, Debug)]
struct PreparedKeys {
    fuzzy: Vec<(String, String)>,
    substring: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct TextSearchIndex<T> {
    items: Vec<T>,
    keys: Vec<PreparedKeys>,
}

impl<T: Clone> TextSearchIndex<T> {
    pub fn new(items: Vec<T>, keys: impl Fn(&T) -> SearchKeys) -> Self {
        let keys = items
            .iter()
            .map(|item| {
                let keys = keys(item);
                PreparedKeys {
                    fuzzy: keys
                        .fuzzy
                        .into_iter()
                        .filter(|v| !v.is_empty())
                        .map(|v| {
                            let stripped = strip(&v);
                            let folded = stripped.to_lowercase();
                            (stripped, folded)
                        })
                        .collect(),
                    substring: keys
                        .substring
                        .into_iter()
                        .filter(|v| !v.is_empty())
                        .map(|v| fold(&v))
                        .collect(),
                }
            })
            .collect();
        Self { items, keys }
    }

    pub fn update(&self, items: Vec<T>, keys: impl Fn(&T) -> SearchKeys) -> Self {
        Self::new(items, keys)
    }

    pub fn search(&self, query: &str) -> Vec<T> {
        let terms: Vec<(String, String)> = query
            .split_whitespace()
            .map(|term| (strip(term), fold(term)))
            .filter(|(_, folded)| !folded.is_empty())
            .collect();
        if terms.is_empty() {
            return self.items.clone();
        }
        let mut ranked: Vec<(usize, f32)> = Vec::new();
        'items: for (index, keys) in self.keys.iter().enumerate() {
            let mut total = 0.0;
            for (stripped, folded) in &terms {
                let mut best: Option<f32> = None;
                for (_, name_folded) in &keys.fuzzy {
                    if name_folded.starts_with(folded) {
                        best = Some(best.map_or(FUZZY_PREFIX, |old| old.max(FUZZY_PREFIX)));
                    } else if name_folded.contains(folded) {
                        best = Some(best.map_or(FUZZY_SUBSTRING, |old| old.max(FUZZY_SUBSTRING)));
                    } else if let Some(score) = subsequence_score(stripped, name_folded) {
                        best = Some(best.map_or(FUZZY_SUBSEQUENCE + score, |old| {
                            old.max(FUZZY_SUBSEQUENCE + score)
                        }));
                    }
                }
                for text in &keys.substring {
                    if text.contains(folded) {
                        best = Some(best.map_or(SUBSTRING, |old| old.max(SUBSTRING)));
                    }
                }
                let Some(hit) = best else {
                    continue 'items;
                };
                total += hit;
            }
            ranked.push((index, total));
        }
        ranked.sort_by(|left, right| right.1.total_cmp(&left.1).then(left.0.cmp(&right.0)));
        ranked
            .into_iter()
            .map(|(index, _)| self.items[index].clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_terms_match_word_starts_not_noise() {
        let index = TextSearchIndex::new(
            vec!["compact", "Refactor build", "Copy transcript"],
            |s: &&str| SearchKeys {
                fuzzy: vec![(*s).into()],
                substring: vec![],
            },
        );
        assert_eq!(index.search("cpt"), vec!["compact", "Copy transcript"]);
        assert!(index.search("fab").is_empty());
        assert_eq!(index.search("comp")[0], "compact");
    }
}
