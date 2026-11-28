//! Exact no-space `fuzzysort.single` scoring used by the session-reference
//! candidate index. This mirrors fuzzysort 4.0.2 for the only invocation
//! shape reachable from `@deepseek-ai/dsh-text-search`: whitespace-free terms.

use super::unicode_normalization::nfkd;

const REMAP_FROM: &[char] = &[
    '\\', '"', '`', '‘', '’', '‚', '‛', '“', '”', '„', '‟', '«', '»', '‹', '›', '‐', '–', '—', '−',
    '⁄', '∕', '…', 'ø', 'Ø', 'ł', 'Ł', 'đ', 'Đ', 'ð', 'Ð', 'ı', 'ħ', 'Ħ', 'ŧ', 'Ŧ',
];
const REMAP_TO: &[char] = &[
    '/', '\'', '\'', '\'', '\'', '\'', '\'', '\'', '\'', '\'', '\'', '\'', '\'', '\'', '\'', '-',
    '-', '-', '-', '/', '/', '.', 'o', 'O', 'l', 'L', 'd', 'D', 'd', 'D', 'i', 'h', 'H', 't', 'T',
];

fn remap_chars(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if let Some(index) = REMAP_FROM.iter().position(|candidate| *candidate == ch) {
            out.push(REMAP_TO[index]);
            continue;
        }
        let normalized = nfkd(&ch.to_string());
        let mut chars = normalized.chars();
        if let (Some(first), None) = (chars.next(), chars.next()) {
            if first.is_ascii() {
                out.push(first);
                continue;
            }
        }
        out.push(ch);
    }
    out
}

fn utf16_codes(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

struct PreparedTarget {
    lower_codes: Vec<u16>,
    beginnings: Vec<usize>,
    beginnings_len: usize,
    next_beginnings: Vec<usize>,
}

fn ascii_alnum(code: u16) -> bool {
    (48..=57).contains(&code) || (65..=90).contains(&code) || (97..=122).contains(&code)
}

fn beginning_positions(codes: &[u16]) -> Vec<usize> {
    let mut positions = Vec::new();
    let mut was_alnum = false;
    let mut was_upper = false;
    for (index, code) in codes.iter().copied().enumerate() {
        let alnum = ascii_alnum(code);
        let upper = (65..=90).contains(&code);
        if (upper && !was_upper) || !was_alnum || !alnum {
            positions.push(index);
        }
        was_alnum = alnum;
        was_upper = upper;
    }
    positions
}

fn prepare_target(text: &str) -> PreparedTarget {
    let remapped = remap_chars(text);
    let original_codes = utf16_codes(&remapped);
    let lower_codes = utf16_codes(&remapped.to_lowercase());
    let positions = beginning_positions(&original_codes);
    let beginnings_len = positions.len();
    let target_len = lower_codes.len();
    let mut next = vec![target_len; target_len];
    let mut fill = 0usize;
    for position in positions.iter().copied() {
        while fill < position {
            next[fill] = position;
            fill += 1;
        }
    }
    PreparedTarget {
        lower_codes,
        beginnings: positions,
        beginnings_len,
        next_beginnings: next,
    }
}

fn prepare_query(text: &str) -> Vec<u16> {
    utf16_codes(&remap_chars(text.trim()).to_lowercase())
}

fn index_of(haystack: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(from.min(haystack.len()));
    }
    if from >= haystack.len() || needle.len() > haystack.len().saturating_sub(from) {
        return None;
    }
    (from..=haystack.len() - needle.len())
        .find(|index| haystack[*index..*index + needle.len()] == *needle)
}

fn next_beginning(next: &[usize], index: usize, target_len: usize) -> usize {
    if index < next.len() {
        next[index]
    } else {
        target_len
    }
}

fn calculate_score(
    matches: &[usize],
    search_len: usize,
    target_len: usize,
    strict: bool,
    beginning_len: usize,
    substring: bool,
    substring_start: bool,
    substring_end: bool,
) -> f64 {
    let mut score = 0.0f64;
    let mut groups = 0usize;
    for index in 1..search_len {
        if matches[index] as isize - matches[index - 1] as isize != 1 {
            score -= matches[index] as f64;
            groups += 1;
        }
    }
    let unmatched_distance =
        matches[search_len - 1] as isize - matches[0] as isize - (search_len as isize - 1);
    score -= (12.0 + unmatched_distance as f64) * groups as f64;
    if matches[0] != 0 {
        score -= matches[0] as f64 * matches[0] as f64 * 0.2;
    }
    if !strict {
        score *= 1000.0;
    } else if beginning_len > 24 {
        score *= (beginning_len - 24) as f64 * 10.0;
    }

    let length_penalty = (target_len as f64 - search_len as f64) / 2.0;
    score -= length_penalty;
    let substring_bonus = 1.0 + search_len as f64 * search_len as f64;
    if substring {
        score /= substring_bonus;
    }
    if substring_start {
        score /= substring_bonus;
    }
    score -= length_penalty;
    if substring_end {
        score + (4.0f64).min(-score / 2.0)
    } else {
        score
    }
}

pub(crate) struct FuzzySingleResult {
    pub(crate) score: f64,
    pub(crate) indexes: Vec<usize>,
}

fn normalize_score(value: f64) -> f64 {
    if value > 1.0 {
        value
    } else {
        std::f64::consts::E.powf((((-value + 1.0).powf(0.04307)) - 1.0) * -2.0)
    }
}

fn materialize(raw_score: f64, indexes: Vec<usize>) -> FuzzySingleResult {
    FuzzySingleResult {
        score: normalize_score(raw_score),
        indexes,
    }
}

fn algorithm(search_codes: &[u16], target: &PreparedTarget) -> Option<FuzzySingleResult> {
    let target_codes = &target.lower_codes;
    let search_len = search_codes.len();
    let target_len = target_codes.len();
    if search_len == 0 || target_len == 0 {
        return None;
    }

    let mut simple_match = vec![0usize; search_len];
    let mut search_i = 0usize;
    let mut target_i = 0usize;
    loop {
        if search_codes[search_i] == target_codes[target_i] {
            simple_match[search_i] = target_i;
            search_i += 1;
            if search_i == search_len {
                break;
            }
        }
        target_i += 1;
        if target_i >= target_len {
            return None;
        }
    }

    if search_len == 1 {
        let search_code = search_codes[0];
        let mut scan = if simple_match[0] == 0 {
            0
        } else {
            next_beginning(&target.next_beginnings, simple_match[0] - 1, target_len)
        };
        while scan < target_len && search_code != target_codes[scan] {
            scan = next_beginning(&target.next_beginnings, scan, target_len);
        }
        let strict = scan < target_len;
        let match_i = if strict { scan } else { simple_match[0] };
        let mut result_score = if match_i == 0 {
            0.0
        } else {
            -(match_i as f64) * match_i as f64 * 0.2
        };
        if !strict {
            result_score *= 1000.0;
        } else if target.beginnings_len > 24 {
            result_score *= (target.beginnings_len - 24) as f64 * 10.0;
        }
        return Some(materialize(
            result_score - (target_len as f64 - 1.0),
            vec![match_i],
        ));
    }

    let mut strict = false;
    let mut strict_match = vec![0usize; search_len];
    let mut strict_len = 0usize;
    let beginning_len = target.beginnings_len;

    let substring_i = if search_len <= 1 {
        None
    } else {
        index_of(target_codes, search_codes, simple_match[0])
    };
    let is_substring = substring_i.is_some();
    let mut substring_i = substring_i.unwrap_or(0);
    let mut substring_start = is_substring
        && (substring_i == 0
            || next_beginning(&target.next_beginnings, substring_i - 1, target_len) == substring_i);

    if substring_start && substring_i == simple_match[0] {
        strict = true;
    } else {
        let mut target_i = if simple_match[0] == 0 {
            0
        } else {
            next_beginning(&target.next_beginnings, simple_match[0] - 1, target_len)
        };
        let mut backtracks = 0usize;
        search_i = 0;
        if target_i != target_len {
            loop {
                if target_i >= target_len {
                    if search_i == 0 {
                        break;
                    }
                    backtracks += 1;
                    if backtracks > 200 {
                        break;
                    }
                    search_i -= 1;
                    if strict_len == 0 {
                        break;
                    }
                    strict_len -= 1;
                    let previous = strict_match[strict_len];
                    target_i = next_beginning(&target.next_beginnings, previous, target_len);
                } else if search_codes[search_i] == target_codes[target_i] {
                    strict_match[strict_len] = target_i;
                    strict_len += 1;
                    search_i += 1;
                    if search_i == search_len {
                        strict = true;
                        break;
                    }
                    target_i += 1;
                } else {
                    target_i = next_beginning(&target.next_beginnings, target_i, target_len);
                }
            }
        }
    }

    if is_substring && !substring_start {
        let mut scan = 0usize;
        while scan < target_len {
            if scan > substring_i {
                let mut matched = 0usize;
                while matched < search_len
                    && scan + matched < target_len
                    && search_codes[matched] == target_codes[scan + matched]
                {
                    matched += 1;
                }
                if matched == search_len {
                    substring_i = scan;
                    substring_start = true;
                    break;
                }
            }
            let advanced = next_beginning(&target.next_beginnings, scan, target_len);
            if advanced <= scan {
                break;
            }
            scan = advanced;
        }
    }

    let matches: Vec<usize> = if !strict {
        if is_substring {
            (0..search_len).map(|index| substring_i + index).collect()
        } else {
            simple_match
        }
    } else if substring_start {
        (0..search_len).map(|index| substring_i + index).collect()
    } else {
        strict_match[..strict_len].to_vec()
    };
    if matches.len() != search_len {
        return None;
    }

    let match_end = matches[search_len - 1] + 1;
    let substring_end = is_substring
        && match_end as isize - matches[0] as isize == search_len as isize
        && (match_end == target_len
            || next_beginning(&target.next_beginnings, match_end - 1, target_len) == match_end);
    let raw_score = calculate_score(
        &matches,
        search_len,
        target_len,
        strict,
        beginning_len,
        is_substring,
        substring_start,
        substring_end,
    );
    Some(materialize(raw_score, matches))
}

fn algorithm2(search_codes: &[u16], target: &PreparedTarget) -> Option<FuzzySingleResult> {
    let target_codes = &target.lower_codes;
    let target_len = target_codes.len();
    let first_code = search_codes[0];
    let second_code = search_codes[1];

    let mut first = 0usize;
    while first >= target_len || target_codes[first] != first_code {
        first += 1;
        if first >= target_len {
            return None;
        }
    }
    let mut second = first + 1;
    while second >= target_len || target_codes[second] != second_code {
        second += 1;
        if second >= target_len {
            return None;
        }
    }

    let beginnings = &target.beginnings;
    let start = 0usize;
    let end = beginnings.len();

    let substring_i_initial = index_of(target_codes, search_codes, first);
    let substring = substring_i_initial.is_some();
    let mut substring_i = substring_i_initial.unwrap_or(0);
    let mut low = beginnings.partition_point(|beginning| *beginning < substring_i);
    let mut substring_start = substring && low < end && beginnings[low] == substring_i;
    let mut strict = substring_start && substring_i == first;

    if !strict {
        let mut first_beginning = start;
        while first_beginning < end && beginnings[first_beginning] < first {
            first_beginning += 1;
        }

        let mut backtracks = 0usize;
        while first_beginning < end {
            let strict_first = beginnings[first_beginning];
            if strict_first >= target_len || target_codes[strict_first] != first_code {
                first_beginning += 1;
                continue;
            }

            let consecutive = strict_first + 1;
            if consecutive < target_len && target_codes[consecutive] == second_code {
                first = strict_first;
                second = consecutive;
                strict = true;
                break;
            }

            let mut second_beginning = first_beginning + 1;
            while second_beginning < end && beginnings[second_beginning] <= consecutive {
                second_beginning += 1;
            }
            while second_beginning < end
                && target_codes[beginnings[second_beginning]] != second_code
            {
                second_beginning += 1;
            }
            if second_beginning < end {
                first = strict_first;
                second = beginnings[second_beginning];
                strict = true;
                break;
            }

            backtracks += 1;
            if backtracks > 200 {
                break;
            }
            first_beginning += 1;
        }
    }

    if substring && !substring_start {
        while low < end && beginnings[low] <= substring_i {
            low += 1;
        }
        while low < end {
            let index = beginnings[low];
            if index + 1 < target_len
                && target_codes[index] == first_code
                && target_codes[index + 1] == second_code
            {
                substring_i = index;
                substring_start = true;
                break;
            }
            low += 1;
        }
    }

    if substring && (!strict || substring_start) {
        first = substring_i;
        second = substring_i + 1;
    }

    let mut result_score = if second as isize - first as isize == 1 {
        0.0
    } else {
        first as f64 - second as f64 * 2.0 - 11.0
    };
    if first != 0 {
        result_score -= first as f64 * first as f64 * 0.2;
    }
    if !strict {
        result_score *= 1000.0;
    } else if end - start > 24 {
        result_score *= (end - start - 24) as f64 * 10.0;
    }

    let length_penalty = (target_len as f64 - 2.0) / 2.0;
    result_score -= length_penalty;
    if substring {
        result_score /= 5.0;
    }
    if substring_start {
        result_score /= 5.0;
    }
    result_score -= length_penalty;
    let substring_end = substring
        && second == first + 1
        && (second + 1 == target_len || beginnings.binary_search(&(second + 1)).is_ok());
    let raw_score = if substring_end {
        result_score + (4.0f64).min(-result_score / 2.0)
    } else {
        result_score
    };
    Some(materialize(raw_score, vec![first, second]))
}

pub(crate) fn fuzzysort_single_no_space(
    term: &str,
    target_text: &str,
) -> Option<FuzzySingleResult> {
    let search_codes = prepare_query(term);
    if search_codes.is_empty() {
        return None;
    }
    let target = prepare_target(target_text);
    if search_codes.len() == 2 {
        algorithm2(&search_codes, &target)
    } else {
        algorithm(&search_codes, &target)
    }
}

#[cfg(test)]
mod tests {
    use super::fuzzysort_single_no_space;

    fn assert_close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-12, "{actual} != {expected}");
    }

    #[test]
    fn matches_fuzzysort_reference_scores() {
        let cases = [
            (
                "lttl",
                "Latest title",
                0.28894172242908867,
                &[0, 2, 5, 10][..],
            ),
            ("fab", "Refactor build", 0.33193002749594847, &[2, 3, 9]),
            ("obo", "o boo", 0.7671004165787753, &[0, 2, 3]),
            ("l", "Latest title", 0.7977787311588389, &[0]),
            ("lt", "Latest title", 0.7162112133813928, &[0, 7]),
            ("tt", "Latest title", 0.34553797774009926, &[2, 5]),
            ("a", "abcdef", 0.851757231483874, &[0]),
            ("ab", "abcdef", 0.905482540484434, &[0, 1]),
            ("abc", "a-b-c", 0.7142402967040917, &[0, 2, 4]),
        ];
        for (term, target, score, indexes) in cases {
            let result = fuzzysort_single_no_space(term, target).unwrap();
            assert_close(result.score, score);
            assert_eq!(result.indexes, indexes);
        }
        assert!(fuzzysort_single_no_space("x", "Latest title").is_none());
    }
}
