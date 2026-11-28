//! Search exclusion rules and persisted workspace-search preferences.
//!
//! This is a direct port of `packages/client/ui-sidebar-files/src/client/search-rules.ts`.
//! Rule paths are literal workspace-relative names/paths, never glob patterns.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One exclusion rule as the settings list shows and stores it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExclusionRule {
    /// Normalized name or `/`-separated workspace-relative path of a file or directory.
    pub path: String,
    /// Whether the search leaves this path out now.
    pub enabled: bool,
}

/// Why a typed rule path was refused; each reason has its own `settings.invalid.*` line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleInvalidReason {
    Empty,
    Nul,
    Absolute,
    Parent,
    Glob,
}

/// A typed rule path after normalization, or why it was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RulePathResult {
    Ok { path: String },
    Invalid { reason: RuleInvalidReason },
}

impl RulePathResult {
    pub fn ok(path: impl Into<String>) -> Self {
        Self::Ok { path: path.into() }
    }

    pub fn invalid(reason: RuleInvalidReason) -> Self {
        Self::Invalid { reason }
    }

    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Ok { path } => Some(path),
            Self::Invalid { .. } => None,
        }
    }
}

/// The search panel's persisted choices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSearchPreferences {
    /// Exclusion rules, newest first.
    pub rules: Vec<ExclusionRule>,
    /// Whether results include hidden entries.
    #[serde(rename = "showHidden")]
    pub show_hidden: bool,
    /// Whether the search leaves out entries the workspace's `.gitignore` files ignore.
    #[serde(rename = "respectGitignore")]
    pub respect_gitignore: bool,
}

/// Sparse preferences patch; `None` means the field is absent rather than default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSearchPreferencesPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<Vec<ExclusionRule>>,
    #[serde(
        default,
        rename = "showHidden",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_hidden: Option<bool>,
    #[serde(
        default,
        rename = "respectGitignore",
        skip_serializing_if = "Option::is_none"
    )]
    pub respect_gitignore: Option<bool>,
}

/// Names excluded until the reader changes the list, in restore order.
pub const DEFAULT_EXCLUDED_PATHS: [&str; 19] = [
    ".git",
    ".hg",
    ".next",
    ".pnpm-store",
    ".svn",
    ".turbo",
    ".yarn",
    "build",
    "coverage",
    "dist",
    "node_modules",
    ".DS_Store",
    ".Spotlight-V100",
    ".Trashes",
    ".fseventsd",
    "Thumbs.db",
    "desktop.ini",
    "$RECYCLE.BIN",
    "System Volume Information",
];

fn merge_repeated_slashes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_was_slash = false;
    for ch in input.chars() {
        if ch == '/' {
            if !last_was_slash {
                out.push(ch);
            }
            last_was_slash = true;
        } else {
            out.push(ch);
            last_was_slash = false;
        }
    }
    out
}

fn is_js_whitespace(ch: char) -> bool {
    ch.is_whitespace() || ch == '\u{feff}'
}

fn strip_leading_rule_edges(input: &str) -> &str {
    let mut rest = input;
    loop {
        if let Some(next) = rest.strip_prefix("./") {
            rest = next;
            continue;
        }
        let mut chars = rest.chars();
        if chars.next().is_some_and(is_js_whitespace) {
            rest = chars.as_str();
            continue;
        }
        return rest;
    }
}

fn is_absolute_normalized(relative: &str) -> bool {
    relative.starts_with('/')
        || relative.starts_with('~')
        || (relative.len() >= 2
            && relative.as_bytes()[0].is_ascii_alphabetic()
            && relative.as_bytes()[1] == b':')
}

fn has_glob_character(path: &str) -> bool {
    path.chars()
        .any(|ch| matches!(ch, '*' | '?' | '[' | ']' | '{' | '}' | '!'))
}

/// Normalize a typed rule path exactly as the TypeScript reader does.
///
/// The operation trims the outer text, turns `\` into `/`, merges repeated `/`,
/// drops leading `./` and whitespace chains, then drops trailing whitespace and
/// `/`. Internal whitespace is preserved.
pub fn normalize_rule_path(input: &str) -> RulePathResult {
    let slashed = input.trim_matches(is_js_whitespace).replace('\\', "/");
    if slashed.is_empty() {
        return RulePathResult::invalid(RuleInvalidReason::Empty);
    }
    if slashed.contains('\0') {
        return RulePathResult::invalid(RuleInvalidReason::Nul);
    }
    let merged = merge_repeated_slashes(&slashed);
    let relative = strip_leading_rule_edges(&merged);
    if slashed.starts_with('/') || is_absolute_normalized(relative) {
        return RulePathResult::invalid(RuleInvalidReason::Absolute);
    }
    let path = relative.trim_end_matches(|ch: char| is_js_whitespace(ch) || ch == '/');
    if has_glob_character(path) {
        return RulePathResult::invalid(RuleInvalidReason::Glob);
    }
    if path.is_empty() {
        return RulePathResult::invalid(RuleInvalidReason::Empty);
    }
    if path
        .split('/')
        .any(|segment| segment == "." || segment == "..")
    {
        return RulePathResult::invalid(RuleInvalidReason::Parent);
    }
    RulePathResult::ok(path)
}

/// The default rule list, every rule enabled.
pub fn default_rules() -> Vec<ExclusionRule> {
    DEFAULT_EXCLUDED_PATHS
        .iter()
        .map(|path| ExclusionRule {
            path: (*path).to_owned(),
            enabled: true,
        })
        .collect()
}

/// The preferences before the reader changes anything.
pub fn default_search_preferences() -> WorkspaceSearchPreferences {
    WorkspaceSearchPreferences {
        rules: default_rules(),
        show_hidden: false,
        respect_gitignore: true,
    }
}

/// Add-rule result, preserving the invalid branch's exact reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddRuleResult {
    Ok { rules: Vec<ExclusionRule> },
    Invalid { reason: RuleInvalidReason },
}

/// Add a typed rule at the top of the list, enabled. An existing normalized
/// path is enabled and moved to the top instead of being duplicated.
pub fn add_rule(rules: &[ExclusionRule], input: &str) -> AddRuleResult {
    let path = match normalize_rule_path(input) {
        RulePathResult::Ok { path } => path,
        RulePathResult::Invalid { reason } => return AddRuleResult::Invalid { reason },
    };
    let mut next = Vec::with_capacity(rules.len() + 1);
    next.push(ExclusionRule {
        path: path.clone(),
        enabled: true,
    });
    next.extend(rules.iter().filter(|rule| rule.path != path).cloned());
    AddRuleResult::Ok { rules: next }
}

/// Remove one rule; an unlisted path leaves the list unchanged.
pub fn remove_rule(rules: &[ExclusionRule], path: &str) -> Vec<ExclusionRule> {
    rules
        .iter()
        .filter(|rule| rule.path != path)
        .cloned()
        .collect()
}

/// Enable or disable one rule in place; an unlisted path leaves the list unchanged.
pub fn set_rule_enabled(rules: &[ExclusionRule], path: &str, enabled: bool) -> Vec<ExclusionRule> {
    rules
        .iter()
        .map(|rule| {
            if rule.path == path && rule.enabled != enabled {
                ExclusionRule {
                    path: path.to_owned(),
                    enabled,
                }
            } else {
                rule.clone()
            }
        })
        .collect()
}

/// The enabled rules' paths, in list order.
pub fn enabled_paths(rules: &[ExclusionRule]) -> Vec<String> {
    rules
        .iter()
        .filter(|rule| rule.enabled)
        .map(|rule| rule.path.clone())
        .collect()
}

/// Whether a rule list equals the default list exactly: same paths in the same
/// order, every rule enabled.
pub fn is_default_rules(rules: &[ExclusionRule]) -> bool {
    rules.len() == DEFAULT_EXCLUDED_PATHS.len()
        && rules
            .iter()
            .enumerate()
            .all(|(index, rule)| rule.enabled && rule.path == DEFAULT_EXCLUDED_PATHS[index])
}

fn read_rules(value: &[Value]) -> Vec<ExclusionRule> {
    let mut parsed = Vec::<ExclusionRule>::new();
    for rule in value {
        let Some(object) = rule.as_object() else {
            continue;
        };
        let (Some(path), Some(enabled)) = (
            object.get("path").and_then(Value::as_str),
            object.get("enabled").and_then(Value::as_bool),
        ) else {
            continue;
        };
        let RulePathResult::Ok { path } = normalize_rule_path(path) else {
            continue;
        };
        if parsed.iter().any(|kept| kept.path == path) {
            continue;
        }
        parsed.push(ExclusionRule { path, enabled });
    }
    parsed
}

/// Read preferences back from an untrusted persisted JSON value. Each field is
/// optional independently; malformed rules are dropped and duplicates after
/// normalization keep only their first occurrence.
pub fn read_search_preferences(value: &Value) -> WorkspaceSearchPreferences {
    let defaults = default_search_preferences();
    let Some(object) = value.as_object() else {
        return defaults;
    };
    WorkspaceSearchPreferences {
        rules: object
            .get("rules")
            .and_then(Value::as_array)
            .map_or_else(|| defaults.rules.clone(), |rules| read_rules(rules)),
        show_hidden: object
            .get("showHidden")
            .and_then(Value::as_bool)
            .unwrap_or(defaults.show_hidden),
        respect_gitignore: object
            .get("respectGitignore")
            .and_then(Value::as_bool)
            .unwrap_or(defaults.respect_gitignore),
    }
}

/// The fields of preferences that differ from the defaults. Fields absent here
/// are intentionally absent from browser storage so future defaults reach them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedWorkspaceSearchPreferences {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<Vec<ExclusionRule>>,
    #[serde(
        default,
        rename = "showHidden",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_hidden: Option<bool>,
    #[serde(
        default,
        rename = "respectGitignore",
        skip_serializing_if = "Option::is_none"
    )]
    pub respect_gitignore: Option<bool>,
}

impl ChangedWorkspaceSearchPreferences {
    pub fn is_empty(&self) -> bool {
        self.rules.is_none() && self.show_hidden.is_none() && self.respect_gitignore.is_none()
    }
}

/// Compute the sparse persisted representation of one complete preference value.
pub fn changed_search_preferences(
    preferences: &WorkspaceSearchPreferences,
) -> Option<ChangedWorkspaceSearchPreferences> {
    let defaults = default_search_preferences();
    let mut changed = ChangedWorkspaceSearchPreferences::default();
    if !is_default_rules(&preferences.rules) {
        changed.rules = Some(preferences.rules.clone());
    }
    if preferences.show_hidden != defaults.show_hidden {
        changed.show_hidden = Some(preferences.show_hidden);
    }
    if preferences.respect_gitignore != defaults.respect_gitignore {
        changed.respect_gitignore = Some(preferences.respect_gitignore);
    }
    (!changed.is_empty()).then_some(changed)
}

/// Whether the tree treats an entry as hidden: its name starts with `.`.
pub fn is_hidden_entry(name: &str) -> bool {
    name.starts_with('.')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ok_path(input: &str) -> String {
        normalize_rule_path(input).path().unwrap().to_owned()
    }

    #[test]
    fn normalization_matches_oracle_edge_cases() {
        for (input, expected) in [
            ("node_modules", "node_modules"),
            (" System Volume Information ", "System Volume Information"),
            ("packages\\app\\dist", "packages/app/dist"),
            ("././a", "a"),
            (".//a", "a"),
            ("a//b///c", "a/b/c"),
            ("./././/cache///", "cache"),
            (" .\\.\\cache\\ ", "cache"),
            ("./parent/C:/cache", "parent/C:/cache"),
            ("./ cache", "cache"),
            ("cache/ /\t/\n/", "cache"),
            ("./\u{00a0}cache\u{feff}/\u{00a0}/", "cache"),
            (
                "./ cache dir / nested folder / ",
                "cache dir / nested folder",
            ),
        ] {
            assert_eq!(ok_path(input), expected, "input {input:?}");
            assert_eq!(ok_path(expected), expected);
        }
    }

    #[test]
    fn invalid_reasons_match_oracle() {
        for (input, reason) in [
            ("", RuleInvalidReason::Empty),
            ("   ", RuleInvalidReason::Empty),
            ("./", RuleInvalidReason::Empty),
            ("./ . / ", RuleInvalidReason::Parent),
            ("a\0b", RuleInvalidReason::Nul),
            ("/abs", RuleInvalidReason::Absolute),
            ("\\\\server\\share", RuleInvalidReason::Absolute),
            ("C:\\x", RuleInvalidReason::Absolute),
            ("c:x", RuleInvalidReason::Absolute),
            ("~", RuleInvalidReason::Absolute),
            ("./~cache", RuleInvalidReason::Absolute),
            ("./ /cache", RuleInvalidReason::Absolute),
            ("..", RuleInvalidReason::Parent),
            ("a/./b", RuleInvalidReason::Parent),
            ("*.log", RuleInvalidReason::Glob),
            ("!dist", RuleInvalidReason::Glob),
        ] {
            assert_eq!(
                normalize_rule_path(input),
                RulePathResult::Invalid { reason },
                "input {input:?}"
            );
        }
    }

    #[test]
    fn list_editing_matches_oracle() {
        let rules = vec![
            ExclusionRule {
                path: "a".into(),
                enabled: true,
            },
            ExclusionRule {
                path: "dist".into(),
                enabled: false,
            },
        ];
        let AddRuleResult::Ok { rules: added } = add_rule(&rules, "dist/") else {
            panic!("valid rule refused")
        };
        assert_eq!(
            added[0],
            ExclusionRule {
                path: "dist".into(),
                enabled: true
            }
        );
        assert_eq!(added.len(), 2);
        assert_eq!(enabled_paths(&added), ["dist", "a"]);
        assert!(is_default_rules(&default_rules()));
        assert!(!is_default_rules(&[]));
    }

    #[test]
    fn stored_preferences_are_read_field_by_field() {
        let stored = json!({
            "rules": [
                null,
                "dist",
                {"path": "../x", "enabled": true},
                {"path": "./out/", "enabled": false},
                {"path": "out", "enabled": true},
                {"path": "a\\b", "enabled": true}
            ],
            "showHidden": false
        });
        assert_eq!(
            read_search_preferences(&stored),
            WorkspaceSearchPreferences {
                rules: vec![
                    ExclusionRule {
                        path: "out".into(),
                        enabled: false
                    },
                    ExclusionRule {
                        path: "a/b".into(),
                        enabled: true
                    },
                ],
                show_hidden: false,
                respect_gitignore: true,
            }
        );
        assert_eq!(
            read_search_preferences(&Value::Null),
            default_search_preferences()
        );
    }

    #[test]
    fn sparse_changes_follow_defaults() {
        assert_eq!(
            changed_search_preferences(&default_search_preferences()),
            None
        );
        let mut preferences = default_search_preferences();
        preferences.show_hidden = true;
        let changed = changed_search_preferences(&preferences).unwrap();
        assert_eq!(changed.show_hidden, Some(true));
        assert_eq!(changed.rules, None);
    }
}
