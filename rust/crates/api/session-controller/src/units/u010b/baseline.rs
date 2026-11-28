//! Authoritative-list merge that preserves already visible relative order.

use std::collections::HashSet;
use std::hash::Hash;

/// Merge an authoritative baseline without moving identities already visible to
/// the client. Baseline-only identities are inserted relative to the nearest
/// following known identity; identities absent from the baseline are removed.
///
/// When the baseline repeats an identity, the last baseline row owns the value,
/// matching JavaScript `Map#set` semantics.
pub fn merge_ordered_baseline<T, K, F>(current: &[T], baseline: &[T], key_of: F) -> Vec<T>
where
    T: Clone,
    K: Eq + Hash,
    F: Fn(&T) -> K,
{
    use std::collections::HashMap;

    let mut baseline_by_key = HashMap::new();
    for value in baseline {
        baseline_by_key.insert(key_of(value), value.clone());
    }

    let mut merged: Vec<T> = current
        .iter()
        .filter_map(|value| baseline_by_key.get(&key_of(value)).cloned())
        .collect();
    let mut merged_keys: HashSet<K> = merged.iter().map(&key_of).collect();

    for (index, value) in baseline.iter().enumerate() {
        let key = key_of(value);
        if merged_keys.contains(&key) {
            continue;
        }
        let mut insertion = merged.len();
        for candidate in baseline.iter().skip(index + 1) {
            let candidate_key = key_of(candidate);
            if let Some(known) = merged.iter().position(|item| key_of(item) == candidate_key) {
                insertion = known;
                break;
            }
        }
        merged.insert(insertion, value.clone());
        merged_keys.insert(key);
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::merge_ordered_baseline;

    #[test]
    fn preserves_visible_order_and_anchors_new_rows_before_following_known_rows() {
        let current = vec!["a", "c", "e"];
        let baseline = vec!["x", "a", "y", "c", "z", "e", "tail"];
        assert_eq!(
            merge_ordered_baseline(&current, &baseline, |value| *value),
            vec!["x", "a", "y", "c", "z", "e", "tail"]
        );
    }

    #[test]
    fn removes_absent_rows_and_appends_unanchored_rows_in_baseline_order() {
        let current = vec!["gone", "b"];
        let baseline = vec!["n1", "n2", "b"];
        assert_eq!(
            merge_ordered_baseline(&current, &baseline, |value| *value),
            vec!["n1", "n2", "b"]
        );
    }
}
