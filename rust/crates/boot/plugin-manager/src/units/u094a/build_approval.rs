//! pnpm `allowBuilds` policy extraction and approval edits.

use regex::Regex;
use std::fs;
use std::path::Path;

pub const UNDECIDED_BUILD: &str = "ignored-builds";

/// Whether a git dependency key carries credentials in its URL.
pub fn carries_credential(name: &str) -> bool {
    Regex::new(r"(?i)(?:git\+)?https?://[^/\s]+@")
        .unwrap()
        .is_match(name)
}

/// Read exact keys pnpm reported as ignored build scripts or refused git prepares.
pub fn blocked_build_names(output: &str) -> Vec<String> {
    let ignored = Regex::new(r"Ignored build scripts: ([^\n]+)")
        .unwrap()
        .captures(output)
        .and_then(|captures| captures.get(1).map(|m| m.as_str().to_owned()))
        .unwrap_or_default();
    let git = Regex::new(r"ERR_PNPM_GIT_DEP_PREPARE_NOT_ALLOWED\s+([^\s]+)")
        .unwrap()
        .captures(output)
        .and_then(|captures| captures.get(1).map(|m| m.as_str().to_owned()));
    ignored
        .split(',')
        .map(str::trim)
        .chain(git.as_deref().into_iter())
        .filter(|name| !name.is_empty() && !name.contains(['*', '?']) && !carries_credential(name))
        .map(str::to_owned)
        .collect()
}

fn policy_path(dir: &Path) -> std::path::PathBuf {
    dir.join("pnpm-workspace.yaml")
}

fn parse_policy(text: &str) -> (Vec<String>, Vec<String>) {
    let mut keys = Vec::new();
    let mut pending = Vec::new();
    let mut in_builds = false;
    for line in text.lines() {
        if line.starts_with("allowBuilds:") {
            in_builds = true;
            continue;
        }
        if in_builds && !line.starts_with(' ') && !line.starts_with('\t') {
            in_builds = false;
        }
        if !in_builds {
            continue;
        }
        let trimmed = line.trim();
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim_matches(['\'', '"']).to_owned();
        if key.is_empty() || key.contains(['*', '?']) {
            continue;
        }
        keys.push(key.clone());
        if value.trim().trim_matches(['\'', '"']) == UNDECIDED_BUILD {
            pending.push(key);
        }
    }
    (keys, pending)
}

pub fn read_pending_builds(dir: &Path) -> Result<Vec<String>, String> {
    let text = fs::read_to_string(policy_path(dir)).unwrap_or_default();
    if text.contains('&') || text.contains('*') && text.contains("<<:") {
        return Err("allowBuilds must not contain YAML anchors or aliases".into());
    }
    Ok(parse_policy(&text).1)
}

fn write_policy(dir: &Path, entries: &[(String, String)]) -> Result<(), String> {
    let mut text = fs::read_to_string(policy_path(dir)).unwrap_or_else(|_| {
        "packages:\n  - .\n\nnodeLinker: hoisted\nautoInstallPeers: false\n".into()
    });
    let start = text.find("allowBuilds:");
    if let Some(start) = start {
        let tail = &text[start..];
        let end = tail
            .lines()
            .skip(1)
            .position(|line| !line.starts_with(' ') && !line.trim().is_empty())
            .map(|pos| {
                start
                    + tail
                        .lines()
                        .skip(1)
                        .take(pos + 1)
                        .map(|l| l.len() + 1)
                        .sum::<usize>()
            })
            .unwrap_or(text.len());
        text.replace_range(start..end, "");
    }
    if !text.ends_with('\n') {
        text.push('\n');
    }
    if !entries.is_empty() {
        text.push_str("allowBuilds:\n");
        for (key, value) in entries {
            text.push_str(&format!(
                "  {}: {}\n",
                serde_json::to_string(key).unwrap_or_else(|_| format!("'{key}'")),
                value
            ));
        }
    }
    let path = policy_path(dir);
    let temp = path.with_extension("tmp");
    fs::write(&temp, text).map_err(|e| e.to_string())?;
    fs::rename(temp, path).map_err(|e| e.to_string())
}

fn current_entries(dir: &Path) -> Vec<(String, String)> {
    let text = fs::read_to_string(policy_path(dir)).unwrap_or_default();
    let mut entries = Vec::new();
    let mut in_builds = false;
    for line in text.lines() {
        if line.starts_with("allowBuilds:") {
            in_builds = true;
            continue;
        }
        if in_builds && !line.starts_with(' ') && !line.trim().is_empty() {
            break;
        }
        if in_builds {
            if let Some((key, value)) = line.trim().split_once(':') {
                entries.push((
                    key.trim_matches(['\'', '"']).to_owned(),
                    value.trim().to_owned(),
                ));
            }
        }
    }
    entries
}

/// Record blocked build names and return every exact key awaiting a decision.
pub fn record_pending_builds(dir: &Path, output: &str) -> Result<Vec<String>, String> {
    let mut entries = current_entries(dir);
    let known: Vec<String> = entries.iter().map(|(key, _)| key.clone()).collect();
    let mut pending = parse_policy(&fs::read_to_string(policy_path(dir)).unwrap_or_default()).1;
    for name in blocked_build_names(output) {
        if !known.contains(&name) {
            entries.push((name.clone(), format!("'{UNDECIDED_BUILD}'")));
            pending.push(name);
        }
    }
    write_policy(dir, &entries)?;
    Ok(pending)
}

/// Persist approval for names that are still pending; no partial approvals are written.
pub fn approve_builds(dir: &Path, names: &[String]) -> Result<(), String> {
    let pending = read_pending_builds(dir)?;
    if names.iter().any(|name| !pending.contains(name)) {
        return Err("stale-approval".into());
    }
    if names.is_empty() {
        return Ok(());
    }
    let mut entries = current_entries(dir);
    for (key, value) in &mut entries {
        if names.contains(key) {
            *value = "true".into();
        }
    }
    write_policy(dir, &entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extracts_blocked_names_without_wildcards_or_credentials() {
        let names = blocked_build_names(
            "Ignored build scripts: esbuild, @x/y*, git+https://user@host/repo\nERR_PNPM_GIT_DEP_PREPARE_NOT_ALLOWED github.com/a/b",
        );
        assert_eq!(names, ["esbuild", "github.com/a/b"]);
    }
}
