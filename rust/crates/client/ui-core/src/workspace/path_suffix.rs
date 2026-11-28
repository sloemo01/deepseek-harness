//! Distinguishing suffixes for same-titled Workspaces.

use std::collections::HashMap;
use std::hash::Hash;

/// Split into alternating segments and separators, exactly as JS
/// `split(/([\\/])/)`: `/a/b` → `["", "/", "a", "/", "b"]`.
fn path_parts(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for c in path.chars() {
        if c == '/' || c == '\\' {
            out.push(std::mem::take(&mut current));
            out.push(c.to_string());
        } else {
            current.push(c);
        }
    }
    out.push(current);
    out
}

fn suffix(parts: &[String], count: usize) -> String {
    let take = 2 * count - 1;
    parts
        .iter()
        .skip(parts.len().saturating_sub(take))
        .cloned()
        .collect()
}

/// Map every Workspace whose display title another listed Workspace shares to
/// the shortest unique trailing path suffix, preserving the original separators.
pub fn distinguishing_path_suffixes<Id: Clone + Eq + Hash>(
    workspaces: &[(Id, String, String)],
) -> HashMap<Id, String> {
    let rows: Vec<_> = workspaces
        .iter()
        .map(|(id, title, path)| (id, title, path, path_parts(path)))
        .collect();
    let mut out = HashMap::new();
    for (id, title, _, parts) in &rows {
        let peers: Vec<_> = rows
            .iter()
            .filter(|(other_id, other_title, _, _)| *other_id != *id && *other_title == *title)
            .collect();
        if peers.is_empty() {
            continue;
        }
        let mut count = 1;
        while 2 * count - 1 < parts.len()
            && (suffix(parts, count).is_empty()
                || peers
                    .iter()
                    .any(|(_, _, _, peer_parts)| suffix(peer_parts, count) == suffix(parts, count)))
        {
            count += 1;
        }
        out.insert((*id).clone(), suffix(parts, count));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortest_unique_suffix_preserves_separator() {
        let rows = vec![
            ("a".to_string(), "repo".to_string(), "/one/repo".to_string()),
            ("b".to_string(), "repo".to_string(), "/two/repo".to_string()),
            ("c".to_string(), "other".to_string(), "/other".to_string()),
        ];
        let suffixes = distinguishing_path_suffixes(&rows);
        assert_eq!(suffixes.get("a").unwrap(), "one/repo");
        assert_eq!(suffixes.get("b").unwrap(), "two/repo");
        assert!(!suffixes.contains_key("c"));
    }
}
