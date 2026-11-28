//! Exact fuzzysort-compatible single-target matching used by the source text-search
//! contract. The surrounding multilingual key preparation lives in `page_model`.

#[derive(Clone, Debug)]
struct Prepared {
    target: Vec<char>,
    lower: Vec<char>,
    beginnings: Vec<usize>,
    next_beginning: Vec<usize>,
}

fn ascii_beginning(target: &[char], index: usize) -> bool {
    let c = target[index];
    let upper = c.is_ascii_uppercase();
    let alnum = c.is_ascii_alphanumeric();
    if index == 0 {
        return true;
    }
    let previous = target[index - 1];
    let was_upper = previous.is_ascii_uppercase();
    let was_alnum = previous.is_ascii_alphanumeric();
    (upper && !was_upper) || !was_alnum || !alnum
}

fn prepare(target: &str) -> Prepared {
    let target: Vec<char> = target.chars().collect();
    let lower: Vec<char> = target
        .iter()
        .map(|c| {
            let mut lower = c.to_lowercase();
            lower.next().unwrap_or(*c)
        })
        .collect();
    let mut beginnings = Vec::new();
    for index in 0..target.len() {
        if ascii_beginning(&target, index) {
            beginnings.push(index);
        }
    }
    let mut next = vec![target.len(); target.len()];
    let mut fill = 0;
    for &beginning in &beginnings {
        while fill < beginning {
            next[fill] = beginning;
            fill += 1;
        }
    }
    Prepared {
        target,
        lower,
        beginnings,
        next_beginning: next,
    }
}

fn calculate_score(
    matches: &[usize],
    target_len: usize,
    strict: bool,
    beginning_len: usize,
    substring: bool,
    substring_start: bool,
    substring_end: bool,
) -> f64 {
    let search_len = matches.len();
    let mut score = 0.0;
    let mut groups = 0usize;
    for i in 1..search_len {
        if matches[i] - matches[i - 1] != 1 {
            score -= matches[i] as f64;
            groups += 1;
        }
    }
    let unmatched_distance = matches[search_len - 1] - matches[0] + 1 - search_len;
    score -= (12.0 + unmatched_distance as f64) * groups as f64;
    if matches[0] != 0 {
        score -= matches[0] as f64 * matches[0] as f64 * 0.2;
    }
    if !strict {
        score *= 1000.0;
    } else if beginning_len > 24 {
        score *= (beginning_len - 24) as f64 * 10.0;
    }
    let length_penalty = (target_len - search_len) as f64 / 2.0;
    score -= length_penalty;
    let substring_bonus = 1.0 + (search_len * search_len) as f64;
    if substring {
        score /= substring_bonus;
    }
    if substring_start {
        score /= substring_bonus;
    }
    score -= length_penalty;
    if substring_end {
        score + 4.0f64.min(-score / 2.0)
    } else {
        score
    }
}

fn normalize_score(score: f64) -> f64 {
    if score > 1.0 {
        score
    } else {
        std::f64::consts::E.powf(((-score + 1.0).powf(0.04307) - 1.0) * -2.0)
    }
}

fn contiguous_at(lower: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= lower.len() {
        return None;
    }
    (from..=lower.len().saturating_sub(needle.len()))
        .find(|&at| at + needle.len() <= lower.len() && lower[at..at + needle.len()] == *needle)
}

fn is_beginning(prepared: &Prepared, index: usize) -> bool {
    prepared.beginnings.binary_search(&index).is_ok()
}

fn next_beginning_after(prepared: &Prepared, index: usize) -> usize {
    prepared
        .beginnings
        .iter()
        .copied()
        .find(|&beginning| beginning > index)
        .unwrap_or(prepared.target.len())
}

/// fuzzysort 4.0.2's `single` algorithm restricted to the no-whitespace terms the
/// text-search package passes to it. Returns normalized score and target indexes.
pub fn fuzzysort_single(search: &str, target: &str) -> Option<(f64, Vec<usize>)> {
    if search.is_empty() || target.is_empty() {
        return None;
    }
    let search: Vec<char> = search
        .chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect();
    let prepared = prepare(target);
    let target_lower = &prepared.lower;
    let target_len = target_lower.len();
    let search_len = search.len();

    // Greedy simple match is both the cheap existence proof and the fallback alignment.
    let mut simple = Vec::with_capacity(search_len);
    let mut search_i = 0usize;
    let mut target_i = 0usize;
    loop {
        if target_i >= target_len {
            return None;
        }
        if search[search_i] == target_lower[target_i] {
            simple.push(target_i);
            search_i += 1;
            if search_i == search_len {
                break;
            }
        }
        target_i += 1;
    }

    let beginning_len = prepared.beginnings.len().max(1);
    let mut substring_i = if search_len > 1 {
        contiguous_at(target_lower, &search, simple[0])
    } else {
        None
    };
    let mut substring_start = substring_i.is_some_and(|at| at == 0 || is_beginning(&prepared, at));
    let mut strict = substring_start && substring_i == Some(simple[0]);
    let mut strict_matches = Vec::<usize>::new();

    if search_len == 1 {
        let mut match_i = simple[0];
        for &beginning in &prepared.beginnings {
            if target_lower[beginning] == search[0] {
                match_i = beginning;
                strict = true;
                break;
            }
        }
        let mut score = if match_i == 0 {
            0.0
        } else {
            -(match_i as f64 * match_i as f64 * 0.2)
        };
        if !strict {
            score *= 1000.0;
        } else if beginning_len > 24 {
            score *= (beginning_len - 24) as f64 * 10.0;
        }
        score -= target_len as f64 - 1.0;
        return Some((normalize_score(score), vec![match_i]));
    }

    if !strict {
        let mut target_i = if simple[0] == 0 {
            0
        } else {
            prepared.next_beginning[simple[0] - 1]
        };
        let mut search_i = 0usize;
        let mut backtracks = 0usize;
        if target_i != target_len {
            loop {
                if target_i >= target_len {
                    if search_i == 0 || {
                        backtracks += 1;
                        backtracks > 200
                    } {
                        break;
                    }
                    search_i -= 1;
                    let previous = strict_matches.pop().unwrap_or(0);
                    target_i = next_beginning_after(&prepared, previous);
                } else if search[search_i] == target_lower[target_i] {
                    strict_matches.push(target_i);
                    search_i += 1;
                    if search_i == search_len {
                        strict = true;
                        break;
                    }
                    target_i += 1;
                } else {
                    target_i = next_beginning_after(&prepared, target_i);
                }
            }
        }
    }

    if let Some(substring_at) = substring_i {
        if !substring_start {
            for &beginning in &prepared.beginnings {
                if beginning <= substring_at {
                    continue;
                }
                if beginning + search_len <= target_len
                    && target_lower[beginning..beginning + search_len] == *search.as_slice()
                {
                    substring_i = Some(beginning);
                    substring_start = true;
                    break;
                }
            }
        }
    }

    let matches = if !strict {
        if let Some(at) = substring_i {
            (0..search_len).map(|i| at + i).collect::<Vec<_>>()
        } else {
            simple.clone()
        }
    } else if substring_start {
        let at = substring_i.unwrap_or(simple[0]);
        (0..search_len).map(|i| at + i).collect::<Vec<_>>()
    } else {
        strict_matches.clone()
    };
    if matches.len() != search_len {
        return None;
    }
    let match_end = matches[search_len - 1] + 1;
    let substring_end = substring_i.is_some()
        && match_end - matches[0] == search_len
        && (match_end == target_len || is_beginning(&prepared, match_end));
    let score = calculate_score(
        &matches,
        target_len,
        strict,
        beginning_len,
        substring_i.is_some(),
        substring_start,
        substring_end,
    );
    Some((normalize_score(score), matches))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_matches_from_word_start() {
        let result = fuzzysort_single("cpt", "compact").expect("subsequence");
        assert_eq!(result.1, vec![0, 3, 6]);
        assert!((result.0 - 0.3134455933052231).abs() < 0.000001);
    }

    #[test]
    fn exact_is_stronger_than_scattered() {
        let exact = fuzzysort_single("plug", "plugin").unwrap().0;
        let scattered = fuzzysort_single("plg", "plugin manager").unwrap().0;
        assert!(exact > scattered);
        assert!((exact - 0.9410478349305657).abs() < 0.000001);
        assert!((scattered - 0.3553337042939794).abs() < 0.000001);
    }

    #[test]
    fn camel_word_scores_match_fuzzysort() {
        let result = fuzzysort_single("pm", "Plugin Manager").unwrap();
        assert_eq!(result.1, vec![0, 7]);
        assert!((result.0 - 0.712324927054064).abs() < 0.000001);
    }
    #[test]
    fn fuzzysort_reference_cases() {
        let cases: &[(&str, &str, f64, &[usize])] = &[
            ("ab", "aXb", 0.3583683825842572, &[0, 2]),
            ("ab", "xab", 0.7130846041750173, &[1, 2]),
            ("ab", "axxb", 0.3525520327014226, &[0, 3]),
            ("abc", "aXbXXc", 0.3178465626369829, &[0, 2, 5]),
            ("abc", "axbyc", 0.32150357309099925, &[0, 2, 4]),
            ("abc", "ABC", 1.0, &[0, 1, 2]),
            ("abc", "xxabc", 0.6617021573314695, &[2, 3, 4]),
            ("abc", "a-b-c", 0.7142402967040917, &[0, 2, 4]),
            ("abcd", "aXXbcd", 0.3525520327014226, &[0, 3, 4, 5]),
            ("fb", "FooBar", 0.7521648683612847, &[0, 3]),
            ("fb", "foobarbaz", 0.35253844919754357, &[0, 3]),
            ("fb", "fxxb", 0.3525520327014226, &[0, 3]),
            ("cmp", "compact", 0.358359043029282, &[0, 2, 3]),
            ("a", "abc", 0.9076384905613236, &[0]),
            ("a", "xabc", 0.5976120945342838, &[1]),
            ("a", "x-xa", 0.46657642098906693, &[3]),
            ("zz", "azaz", 0.35478326254237025, &[1, 3]),
            ("pgr", "plugin manager", 0.29613722545386983, &[0, 3, 13]),
            ("pig", "plugin manager", 0.29960038143593176, &[0, 4, 11]),
        ];
        for (search, target, expected_score, expected_indexes) in cases {
            let result =
                fuzzysort_single(search, target).unwrap_or_else(|| panic!("{search}/{target}"));
            assert_eq!(&result.1, expected_indexes, "{search}/{target} indexes");
            assert!(
                (result.0 - expected_score).abs() < 0.000001,
                "{search}/{target}: {} vs {expected_score}",
                result.0
            );
        }
    }
}
