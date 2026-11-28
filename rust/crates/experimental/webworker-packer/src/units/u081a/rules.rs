//! Pack rule tables: include/exclude judgement separated from traversal.

pub const EXCLUDE: [&str; 12] = [
    "tests/**",
    "test/**",
    "__tests__/**",
    "coverage/**",
    "**/*.map",
    "**/*.tsbuildinfo",
    "**/*.tgz",
    "**/*.tar",
    "**/*.tar.gz",
    "**/*.d.ts",
    "**/*.d.mts",
    "**/*.d.cts",
];

pub const EXCLUDE_WORKSPACE: [&str; 2] = ["src/**", "dist/**"];

pub const PAGE_ASSETS: [&str; 4] = [
    "node_modules/*/lib/client.js",
    "node_modules/*/lib/client.*.js",
    "node_modules/@*/*/lib/client.js",
    "node_modules/@*/*/lib/client.*.js",
];

pub const IMAGE_ENTRY_SEEDS: [&str; 4] = [
    "@deepseek-ai/dsh-app-boot",
    "@deepseek-ai/dsh-cmdline",
    "@deepseek-ai/dsh-launch-environment",
    "@deepseek-ai/cordis",
];

fn glob_match_here(pattern: &[&str], path: &[&str]) -> bool {
    if pattern.is_empty() {
        return path.is_empty();
    }
    if pattern[0] == "**" {
        for skip in 0..=path.len() {
            if glob_match_here(&pattern[1..], &path[skip..]) {
                return true;
            }
        }
        return false;
    }
    if path.is_empty() {
        return false;
    }
    if !segment_match(pattern[0], path[0]) {
        return false;
    }
    glob_match_here(&pattern[1..], &path[1..])
}

fn segment_match(pattern: &str, text: &str) -> bool {
    fn inner(p: &[u8], t: &[u8]) -> bool {
        if p.is_empty() {
            return t.is_empty();
        }
        if p[0] == b'*' {
            for skip in 0..=t.len() {
                if inner(&p[1..], &t[skip..]) {
                    return true;
                }
            }
            return false;
        }
        if t.is_empty() {
            return false;
        }
        if p[0] == b'?' || p[0] == t[0] {
            return inner(&p[1..], &t[1..]);
        }
        false
    }
    inner(pattern.as_bytes(), text.as_bytes())
}

/// Small picomatch-shaped matcher for slash paths. It intentionally implements only the
/// pattern vocabulary used by these tables: `*`, `?`, `**`, and `!` handled by callers.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
    let path = path.trim_start_matches("./");
    glob_match_here(
        &pattern.split('/').collect::<Vec<_>>(),
        &path.split('/').collect::<Vec<_>>(),
    )
}

pub fn matches_any(patterns: &[&str], path: &str) -> bool {
    patterns.iter().any(|pattern| glob_match(pattern, path))
}

pub fn excluded(path: &str) -> bool {
    matches_any(&EXCLUDE, path)
}
pub fn workspace_excluded(path: &str) -> bool {
    excluded(path) || matches_any(&EXCLUDE_WORKSPACE, path)
}
pub fn page_asset(path: &str) -> bool {
    matches_any(&PAGE_ASSETS, path)
}

/// Predicate implementing npm's package.json `files` allowlist closely enough for the
/// roster's packages: positive entries admit the path or a descendant, `!` subtracts,
/// and package.json is always published.
pub fn published_filter(patterns: &[String]) -> impl Fn(&str) -> bool + '_ {
    let normalized: Vec<(bool, String)> = patterns
        .iter()
        .map(|pattern| {
            let negative = pattern.starts_with('!');
            let body = pattern
                .trim_start_matches('!')
                .trim_start_matches("./")
                .trim_end_matches('/')
                .to_owned();
            (negative, body)
        })
        .collect();
    move |path| {
        if path == "package.json" {
            return true;
        }
        let mut included = normalized.is_empty();
        for (negative, pattern) in &normalized {
            let hit = glob_match(pattern, path) || path.starts_with(&format!("{pattern}/"));
            if hit {
                included = !*negative;
            }
        }
        included
    }
}

/// Collect package names recursively from YAML-ish roster rows already decoded as JSON.
pub fn collect_module_names(
    value: &serde_json::Value,
    names: &mut std::collections::BTreeSet<String>,
) {
    let Some(rows) = value.as_array() else { return };
    for row in rows {
        if let Some(name) = row.get("name").and_then(|value| value.as_str()) {
            if !name.starts_with('.') && (name.starts_with('@') || name.contains('/')) {
                names.insert(package_name_of(name));
            }
        }
        if let Some(config) = row.get("config") {
            collect_module_names(config, names);
        }
        if let Some(insert) = row.get("insert") {
            collect_module_names(insert, names);
        }
    }
}

pub fn package_name_of(specifier: &str) -> String {
    let mut parts = specifier.split('/');
    let first = parts.next().unwrap_or(specifier);
    if first.starts_with('@') {
        format!("{first}/{}", parts.next().unwrap_or(""))
    } else {
        first.into()
    }
}
