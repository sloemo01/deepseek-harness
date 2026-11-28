//! Package manifest reading, DSH compatibility ranges, and bundle discovery.

use std::collections::BTreeSet;

use dsh_prelude::anyhow::{Result, anyhow};
use semver::Version;

use super::files::PackageFiles;

/// A package manifest as read from `package.json`.
pub type Manifest = serde_json::Value;

const SCAN_DEPTH: usize = 3;
const SKIPPED_DIRECTORIES: &[&str] = &[
    "node_modules",
    "test",
    "tests",
    "fixtures",
    "examples",
    "example",
];
const MAX_RANGE_ALTERNATIVES: usize = 256;

/// Read a `package.json`; malformed JSON and non-objects declare no package.
pub async fn read_manifest(files: &PackageFiles, dir: &str) -> Result<Option<Manifest>> {
    let path = if dir.is_empty() {
        "package.json".to_owned()
    } else {
        format!("{dir}/package.json")
    };
    let Some(bytes) = files.read(&path).await? else {
        return Ok(None);
    };
    let value: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => return Ok(None),
    };
    Ok(value.is_object().then_some(value))
}

/// Whether a manifest declares `dsh.bundle` with a patch string or list of strings.
pub fn is_bundle(manifest: Option<&Manifest>) -> bool {
    let Some(bundle) = manifest
        .and_then(|manifest| manifest.get("dsh"))
        .and_then(|dsh| dsh.get("bundle"))
    else {
        return false;
    };
    if let Some(patch) = bundle.get("patch") {
        patch.is_string()
            || patch
                .as_array()
                .is_some_and(|items| items.iter().all(serde_json::Value::is_string))
    } else {
        false
    }
}

/// Whether a manifest literally sets `"private": true`.
pub fn is_private(manifest: Option<&Manifest>) -> bool {
    manifest
        .and_then(|manifest| manifest.get("private"))
        .is_some_and(|value| value.as_bool() == Some(true))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Comparator {
    op: &'static str,
    version: Version,
    text: String,
}

impl Comparator {
    fn new(op: &'static str, version: Version) -> Self {
        let text = format!("{op}{version}");
        Self { op, version, text }
    }
}

fn parse_exact_version(text: &str) -> Option<Version> {
    let text = text.strip_prefix('v').unwrap_or(text);
    if text.is_empty() || text.contains('x') || text.contains('X') || text.contains('*') {
        return None;
    }
    Version::parse(text).ok()
}

fn parse_partial(text: &str) -> Option<(u64, Option<u64>, Option<u64>, bool)> {
    let cleaned = text.strip_prefix('v').unwrap_or(text);
    if cleaned.is_empty() || cleaned.contains('-') || cleaned.contains('+') {
        return None;
    }
    let parts: Vec<&str> = cleaned.split('.').collect();
    if parts.len() > 3 {
        return None;
    }
    fn component(part: Option<&&str>) -> Option<Option<u64>> {
        let Some(part) = part.copied() else {
            return Some(None);
        };
        if part.eq_ignore_ascii_case("x") || part == "*" {
            Some(None)
        } else if !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()) {
            part.parse::<u64>().ok().map(Some)
        } else {
            None
        }
    }
    let major = component(parts.first())??;
    let minor = component(parts.get(1))?;
    let patch = component(parts.get(2))?;
    if parts.len() == 3 && minor.is_none() && patch.is_some() {
        return None;
    }
    let wildcard = parts
        .iter()
        .any(|part| part.eq_ignore_ascii_case("x") || *part == "*");
    Some((major, minor, patch, wildcard))
}

fn upper_for_caret(major: u64, minor: Option<u64>, patch: Option<u64>) -> Option<Version> {
    let (major, minor) = if major == 0 {
        if minor.is_none() {
            (1, 0)
        } else if minor == Some(0) && patch.is_none() {
            (0, 1)
        } else {
            (0, minor? + 1)
        }
    } else {
        (major + 1, 0)
    };
    Version::parse(&format!("{major}.{minor}.0-0")).ok()
}

fn expand_bounded(prefix: char, text: &str) -> Option<Vec<Comparator>> {
    if let Some(version) = parse_exact_version(text) {
        let upper = match prefix {
            '^' => {
                let upper = if version.major == 0 {
                    if version.minor == 0 {
                        Version::parse(&format!("0.0.{}-0", version.patch + 1)).ok()?
                    } else {
                        Version::parse(&format!("0.{}.0-0", version.minor + 1)).ok()?
                    }
                } else {
                    Version::parse(&format!("{}.0.0-0", version.major + 1)).ok()?
                };
                upper
            }
            '~' => Version::parse(&format!("{}.{}.0-0", version.major, version.minor + 1)).ok()?,
            _ => return None,
        };
        return Some(vec![
            Comparator::new(">=", version),
            Comparator::new("<", upper),
        ]);
    }
    let (major, minor, patch, _) = parse_partial(text)?;
    let lower = Version::parse(&format!(
        "{}.{}.{}-0",
        major,
        minor.unwrap_or(0),
        patch.unwrap_or(0)
    ))
    .ok()?;
    let upper = match prefix {
        '^' => upper_for_caret(major, minor, patch)?,
        '~' => {
            if minor.is_none() {
                Version::parse(&format!("{}.0.0-0", major + 1)).ok()?
            } else {
                Version::parse(&format!("{}.{}.0-0", major, minor.unwrap_or(0) + 1)).ok()?
            }
        }
        _ => return None,
    };
    Some(vec![
        Comparator::new(">=", lower),
        Comparator::new("<", upper),
    ])
}

fn expand_plain_partial(text: &str) -> Option<Vec<Comparator>> {
    if let Some(version) = parse_exact_version(text) {
        return Some(vec![Comparator::new("", version)]);
    }
    let (major, minor, patch, _) = parse_partial(text)?;
    if minor.is_none() && patch.is_none() {
        if text == "*" || text.eq_ignore_ascii_case("x") {
            return Some(Vec::new());
        }
        return Some(vec![
            Comparator::new(">=", Version::parse(&format!("{major}.0.0-0")).ok()?),
            Comparator::new("<", Version::parse(&format!("{}.0.0-0", major + 1)).ok()?),
        ]);
    }
    if patch.is_none() {
        let minor = minor?;
        return Some(vec![
            Comparator::new(">=", Version::parse(&format!("{major}.{minor}.0-0")).ok()?),
            Comparator::new(
                "<",
                Version::parse(&format!("{major}.{}.0-0", minor + 1)).ok()?,
            ),
        ]);
    }
    None
}

fn comparator_from_token(token: &str) -> Option<Vec<Comparator>> {
    if token.is_empty() || token == "*" || token.eq_ignore_ascii_case("x") {
        return Some(Vec::new());
    }
    for (prefix, op) in [
        (">=", ">="),
        ("<=", "<="),
        (">", ">"),
        ("<", "<"),
        ("=", "="),
    ] {
        if let Some(rest) = token.strip_prefix(prefix) {
            if rest.trim().is_empty() {
                return None;
            }
            if op == ">=" && matches!(rest, "0" | "0.0" | "0.0.0" | "0.0.0-0") {
                return Some(Vec::new());
            }
            if let Some(version) = parse_exact_version(rest) {
                return Some(vec![Comparator::new(
                    match op {
                        ">=" => ">=",
                        "<=" => "<=",
                        ">" => ">",
                        "<" => "<",
                        "=" => "=",
                        _ => unreachable!(),
                    },
                    version,
                )]);
            }
            if let Some(expanded) = expand_plain_partial(rest) {
                // Comparator operators over partial versions use their boundary
                // expansions in npm's implementation. The common bounded forms
                // are covered by treating the plain expansion as the range.
                if op == "=" {
                    return Some(expanded);
                }
                let (major, minor, patch, _) = parse_partial(rest)?;
                let boundary = Version::parse(&format!(
                    "{}.{}.{}-0",
                    major,
                    minor.unwrap_or(0),
                    patch.unwrap_or(0)
                ))
                .ok()?;
                return Some(vec![Comparator::new(
                    match op {
                        ">=" => ">=",
                        "<=" => "<=",
                        ">" => ">",
                        "<" => "<",
                        _ => unreachable!(),
                    },
                    boundary,
                )]);
            }
            return None;
        }
    }
    if let Some(rest) = token.strip_prefix('^') {
        return expand_bounded('^', rest);
    }
    if let Some(rest) = token.strip_prefix('~') {
        return expand_bounded('~', rest);
    }
    expand_plain_partial(token)
}

fn expand_hyphen(alternative: &str) -> Option<Vec<String>> {
    let re = regex::Regex::new(r"^(.+?)\s+-\s+(.+)$").ok()?;
    let captures = re.captures(alternative.trim())?;
    let lower_text = captures.get(1)?.as_str().trim();
    let upper_text = captures.get(2)?.as_str().trim();
    let lower = if let Some(version) = parse_exact_version(lower_text) {
        if version.pre.is_empty() {
            Comparator::new(">=", Version::parse(&format!("{version}-0")).ok()?)
        } else {
            Comparator::new(">=", version)
        }
    } else {
        let (major, minor, patch, _) = parse_partial(lower_text)?;
        Comparator::new(
            ">=",
            Version::parse(&format!(
                "{}.{}.{}-0",
                major,
                minor.unwrap_or(0),
                patch.unwrap_or(0)
            ))
            .ok()?,
        )
    };
    let upper = if let Some(version) = parse_exact_version(upper_text) {
        Comparator::new(
            "<",
            Version::parse(&format!(
                "{}.{}.{}-0",
                version.major,
                version.minor,
                version.patch + 1
            ))
            .ok()?,
        )
    } else {
        let (major, minor, patch, _) = parse_partial(upper_text)?;
        let version = if patch.is_some() {
            Version::parse(&format!(
                "{}.{}.{}-0",
                major,
                minor.unwrap_or(0),
                patch.unwrap() + 1
            ))
            .ok()?
        } else if minor.is_some() {
            Version::parse(&format!("{}.{}.0-0", major, minor.unwrap() + 1)).ok()?
        } else {
            Version::parse(&format!("{}.0.0-0", major + 1)).ok()?
        };
        Comparator::new("<", version)
    };
    Some(vec![lower.text, upper.text])
}

pub(crate) fn range_alternatives(range: &str) -> Result<Vec<Vec<Comparator>>> {
    let trimmed = range.trim();
    if trimmed.is_empty() || trimmed.starts_with("workspace:") {
        return Err(anyhow!(
            "DSH range {} is not a valid SemVer range",
            serde_json::to_string(range)?
        ));
    }
    let mut alternatives = Vec::new();
    for alternative in trimmed.split("||") {
        let alternative = alternative.trim();
        if alternative.is_empty() {
            continue;
        }
        let tokens = if let Some(expanded) = expand_hyphen(alternative) {
            expanded
        } else {
            alternative.split_whitespace().map(str::to_owned).collect()
        };
        let mut comparators = Vec::new();
        for token in tokens {
            let Some(mut expanded) = comparator_from_token(&token) else {
                return Err(anyhow!(
                    "DSH range {} is not a valid SemVer range",
                    serde_json::to_string(range)?
                ));
            };
            comparators.append(&mut expanded);
        }
        let mut unique = Vec::<Comparator>::new();
        for comparator in comparators {
            if !unique
                .iter()
                .any(|existing| existing.text == comparator.text)
            {
                unique.push(comparator);
            }
        }
        alternatives.push(unique);
    }
    if alternatives.is_empty() {
        alternatives.push(Vec::new());
    }
    Ok(alternatives)
}

fn comparator_accepts(comparator: &Comparator, version: &Version) -> bool {
    match comparator.op {
        "" | "=" => comparator.version == *version,
        ">=" => *version >= comparator.version,
        "<=" => *version <= comparator.version,
        ">" => *version > comparator.version,
        "<" => *version < comparator.version,
        _ => false,
    }
}

fn satisfiable(comparators: &[Comparator]) -> bool {
    let equals = comparators
        .iter()
        .filter(|comparator| matches!(comparator.op, "" | "="))
        .collect::<Vec<_>>();
    if let Some(first) = equals.first() {
        if equals
            .iter()
            .any(|comparator| comparator.version != first.version)
        {
            return false;
        }
        return comparators
            .iter()
            .all(|comparator| comparator_accepts(comparator, &first.version));
    }
    let mut lower: Option<&Comparator> = None;
    let mut upper: Option<&Comparator> = None;
    for comparator in comparators {
        match comparator.op {
            ">" | ">=" => {
                if lower.is_none_or(|current| {
                    comparator.version > current.version
                        || (comparator.version == current.version
                            && comparator.op == ">"
                            && current.op == ">=")
                }) {
                    lower = Some(comparator);
                }
            }
            "<" | "<=" => {
                if upper.is_none_or(|current| {
                    comparator.version < current.version
                        || (comparator.version == current.version
                            && comparator.op == "<"
                            && current.op == "<=")
                }) {
                    upper = Some(comparator);
                }
            }
            _ => {}
        }
    }
    match (lower, upper) {
        (Some(lower), Some(upper)) => {
            lower.version < upper.version
                || (lower.version == upper.version && lower.op == ">=" && upper.op == "<=")
        }
        _ => true,
    }
}

fn valid_range(range: &str) -> bool {
    !range.is_empty() && !range.starts_with("workspace:") && range_alternatives(range).is_ok()
}

fn invalid_range(range: &str) -> anyhow::Error {
    anyhow!(
        "DSH range {} is not a valid SemVer range",
        serde_json::to_string(range).unwrap_or_else(|_| range.to_owned())
    )
}

/// Compute the `engines.dsh` range an index lists for a manifest.
///
/// The conjunction combines one `||` alternative of each distinct DSH peer
/// range, drops unsatisfiable combinations, and returns their npm-comparator
/// rendering. A universal result is represented as absent.
pub fn dsh_range(manifest: &Manifest) -> std::result::Result<Option<String>, anyhow::Error> {
    let declared = manifest
        .get("engines")
        .filter(|engines| engines.is_object())
        .and_then(|engines| engines.get("dsh"));
    let mut ranges = Vec::new();
    if let Some(range) = declared.and_then(serde_json::Value::as_str) {
        ranges.push(range.to_owned());
    } else {
        if let Some(peers) = manifest
            .get("peerDependencies")
            .and_then(serde_json::Value::as_object)
        {
            for (name, range) in peers {
                if regex::Regex::new(r"^@deepseek-ai/dsh(?:-|$)")
                    .unwrap()
                    .is_match(name)
                    && let Some(range) = range.as_str()
                    && !matches!(range, "workspace:*" | "workspace:^" | "workspace:~")
                {
                    ranges.push(range.to_owned());
                }
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut used = Vec::new();
    for range in ranges {
        let trimmed = range.trim().to_owned();
        if trimmed != "*" && seen.insert(trimmed.clone()) {
            used.push(trimmed);
        }
    }
    if used.is_empty() {
        return Ok(None);
    }
    let mut combinations: Vec<Vec<Comparator>> = vec![Vec::new()];
    for range in &used {
        if !valid_range(range) {
            return Err(invalid_range(range));
        }
        let alternatives = range_alternatives(range)?;
        if combinations.len() * alternatives.len() > MAX_RANGE_ALTERNATIVES {
            return Err(anyhow!(
                "DSH peer ranges combine into more than {} alternatives",
                MAX_RANGE_ALTERNATIVES
            ));
        }
        let mut next = Vec::new();
        for prefix in &combinations {
            for alternative in &alternatives {
                let mut combined = prefix.clone();
                for comparator in alternative {
                    if !combined
                        .iter()
                        .any(|existing| existing.text == comparator.text)
                    {
                        combined.push(comparator.clone());
                    }
                }
                if satisfiable(&combined) {
                    next.push(combined);
                }
            }
        }
        combinations = next;
    }
    if combinations.is_empty() {
        return Err(anyhow!(
            "no DSH version satisfies {}: {}",
            if used.len() == 1 {
                "the DSH range"
            } else {
                "every DSH peer range"
            },
            used.join(", ")
        ));
    }
    let mut written = Vec::<String>::new();
    for combination in combinations {
        let text = combination
            .iter()
            .map(|comparator| comparator.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let text = if text.is_empty() {
            "*".to_owned()
        } else {
            text
        };
        if !written.contains(&text) {
            written.push(text);
        }
    }
    if written.iter().any(|text| text == "*") {
        return Ok(None);
    }
    if used.len() == 1 {
        return Ok(Some(used[0].clone()));
    }
    Ok(Some(written.join(" || ")))
}

fn strings(value: Option<&serde_json::Value>) -> Vec<String> {
    value
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn yaml_strings(value: &dsh_prelude::yaml_rust2::Yaml) -> Vec<String> {
    value
        .as_vec()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

async fn workspace_globs(files: &PackageFiles, manifest: Option<&Manifest>) -> Result<Vec<String>> {
    let declared = manifest.and_then(|manifest| manifest.get("workspaces"));
    let mut result = if declared.is_some_and(serde_json::Value::is_array) {
        strings(declared)
    } else {
        strings(declared.and_then(|workspaces| workspaces.get("packages")))
    };
    if let Some(bytes) = files.read("pnpm-workspace.yaml").await? {
        let text = String::from_utf8_lossy(&bytes);
        if let Ok(documents) = dsh_prelude::yaml_rust2::YamlLoader::load_from_str(&text)
            && let Some(root) = documents.first()
            && let Some(packages) = root.as_hash().and_then(|hash| {
                hash.get(&dsh_prelude::yaml_rust2::Yaml::String("packages".into()))
            })
        {
            result.extend(yaml_strings(packages));
        }
    }
    Ok(result
        .into_iter()
        .filter(|glob| !glob.starts_with('!'))
        .collect())
}

fn directories(files: &PackageFiles, dir: &str) -> Vec<String> {
    files
        .directories(dir)
        .into_iter()
        .filter(|name| !name.starts_with('.') && name != "node_modules")
        .collect()
}

fn segment_matches(pattern: &str, name: &str) -> bool {
    let mut regex = String::from("^");
    for (index, part) in pattern.split('*').enumerate() {
        if index > 0 {
            regex.push_str(".*");
        }
        regex.push_str(&regex::escape(part));
    }
    regex.push('$');
    regex::Regex::new(&regex).is_ok_and(|regex| regex.is_match(name))
}

fn expand_glob(files: &PackageFiles, glob: &str) -> Vec<String> {
    let normalized = glob.trim_start_matches("./").trim_end_matches('/');
    let segments: Vec<&str> = normalized
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    if segments.contains(&"..") {
        return Vec::new();
    }
    let mut found = BTreeSet::new();
    fn walk(
        files: &PackageFiles,
        relative: String,
        rest: &[&str],
        depth: usize,
        found: &mut BTreeSet<String>,
    ) {
        let Some((head, tail)) = rest.split_first() else {
            found.insert(relative);
            return;
        };
        if *head == "**" {
            walk(files, relative.clone(), tail, depth, found);
            if depth < SCAN_DEPTH {
                for name in directories(files, &relative) {
                    let child = if relative.is_empty() {
                        name.clone()
                    } else {
                        format!("{relative}/{name}")
                    };
                    walk(files, child, rest, depth + 1, found);
                }
            }
            return;
        }
        for name in directories(files, &relative) {
            if segment_matches(head, &name) {
                let child = if relative.is_empty() {
                    name.clone()
                } else {
                    format!("{relative}/{name}")
                };
                walk(files, child, tail, depth + 1, found);
            }
        }
    }
    walk(files, String::new(), &segments, 0, &mut found);
    found.into_iter().collect()
}

async fn scan(files: &PackageFiles) -> Result<Vec<String>> {
    let mut found = Vec::new();
    async fn walk<'a>(
        files: &'a PackageFiles,
        relative: &'a str,
        depth: usize,
        found: &'a mut Vec<String>,
    ) -> Result<()> {
        for name in directories(files, relative) {
            if SKIPPED_DIRECTORIES.contains(&name.as_str()) {
                continue;
            }
            let child = if relative.is_empty() {
                name.clone()
            } else {
                format!("{relative}/{name}")
            };
            if is_bundle(read_manifest(files, &child).await?.as_ref()) {
                found.push(child);
            } else if depth < SCAN_DEPTH {
                Box::pin(walk(files, &child, depth + 1, found)).await?;
            }
        }
        Ok(())
    }
    walk(files, "", 1, &mut found).await?;
    Ok(found)
}

/// Locate bundle package directories in repository precedence order:
/// root bundle, workspace-declared bundles, then the bounded fallback scan.
pub async fn find_bundle_packages(
    files: &PackageFiles,
    warn: impl Fn(String),
) -> Result<Vec<String>> {
    let manifest = read_manifest(files, "").await?;
    if is_bundle(manifest.as_ref()) {
        return Ok(vec![String::new()]);
    }
    let mut declared = BTreeSet::new();
    for glob in workspace_globs(files, manifest.as_ref()).await? {
        let matches = expand_glob(files, &glob);
        if matches.is_empty() {
            warn(format!(
                "workspace glob {} matches no directory",
                serde_json::to_string(&glob)?
            ));
        }
        for dir in matches {
            if is_bundle(read_manifest(files, &dir).await?.as_ref()) {
                declared.insert(dir);
            }
        }
    }
    let mut result = if declared.is_empty() {
        scan(files).await?
    } else {
        declared.into_iter().collect()
    };
    result.sort();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_and_private_shape() {
        assert!(is_bundle(Some(
            &serde_json::json!({"dsh":{"bundle":{"patch":"a.yml"}}})
        )));
        assert!(is_bundle(Some(
            &serde_json::json!({"dsh":{"bundle":{"patch":[]}}})
        )));
        assert!(!is_bundle(Some(
            &serde_json::json!({"dsh":{"bundle":{"patch":[1]}}})
        )));
        assert!(is_private(Some(&serde_json::json!({"private":true}))));
        assert!(!is_private(Some(&serde_json::json!({"private":"true"}))));
    }

    #[test]
    fn range_behavior() {
        assert_eq!(
            dsh_range(&serde_json::json!({"engines":{"dsh":">=0.2.0"},"peerDependencies":{"@deepseek-ai/dsh":"1"}})).unwrap(),
            Some(">=0.2.0".into())
        );
        assert_eq!(
            dsh_range(&serde_json::json!({"peerDependencies":{"@deepseek-ai/dsh":"*"}})).unwrap(),
            None
        );
        assert!(dsh_range(&serde_json::json!({"engines":{"dsh":"workspace:*"}})).is_err());
        assert_eq!(
            dsh_range(&serde_json::json!({"peerDependencies":{
                "@deepseek-ai/dsh-a":"^0.2.0 || ^0.3.0",
                "@deepseek-ai/dsh-b":">=0.2.1",
                "@deepseek-ai/dsh-c":">=0.2.1"
            }}))
            .unwrap(),
            Some(">=0.2.0 <0.3.0-0 >=0.2.1 || >=0.3.0 <0.4.0-0 >=0.2.1".into())
        );
    }

    #[test]
    fn range_oracle_edge_cases() {
        assert_eq!(
            dsh_range(&serde_json::json!({"peerDependencies":{
                "@deepseek-ai/dsh":"1.0.0 - 2.0.0",
                "@deepseek-ai/dsh-x":">=1.5.0 || <0.5.0"
            }}))
            .unwrap(),
            Some(">=1.0.0-0 <2.0.1-0 >=1.5.0".into())
        );
        assert_eq!(
            dsh_range(&serde_json::json!({"peerDependencies":{"@deepseek-ai/dsh":"^0.1.0","@deepseek-ai/dsh-x":"^0.2.0"}}))
                .unwrap_err()
                .to_string(),
            "no DSH version satisfies every DSH peer range: ^0.1.0, ^0.2.0"
        );
        assert_eq!(
            dsh_range(&serde_json::json!({"peerDependencies":{"@deepseek-ai/dsh":"^0.2.0-rc.1"}}))
                .unwrap(),
            Some("^0.2.0-rc.1".into())
        );
        assert_eq!(
            dsh_range(&serde_json::json!({"peerDependencies":{"@deepseek-ai/dsh":">=0.1.0 || *","@deepseek-ai/dsh-x":"^0.2.0 || *"}})).unwrap(),
            None
        );
        assert_eq!(
            dsh_range(&serde_json::json!({"peerDependencies":{"@deepseek-ai/dsh":"<0.1.0","@deepseek-ai/dsh-x":">=0.2.0"}}))
                .unwrap_err()
                .to_string(),
            "no DSH version satisfies every DSH peer range: <0.1.0, >=0.2.0"
        );
        assert_eq!(
            dsh_range(&serde_json::json!({"peerDependencies":{"@deepseek-ai/dsh":"*","@deepseek-ai/dsh-x":">=0"}})).unwrap(),
            None
        );
    }

    #[test]
    fn discovers_workspace_bundles() {
        let files = PackageFiles::from_strings(&[
            (
                "package.json",
                r#"{"name":"mono","workspaces":{"packages":["plugins/*"]}}"#,
            ),
            (
                "pnpm-workspace.yaml",
                "packages:\n  - tools/**\n  - single\n  - missing\n",
            ),
            (
                "plugins/a/package.json",
                r#"{"name":"a","dsh":{"bundle":{"patch":"x"}}}"#,
            ),
            (
                "tools/group/b/package.json",
                r#"{"name":"b","dsh":{"bundle":{"patch":"x"}}}"#,
            ),
            (
                "single/package.json",
                r#"{"name":"single","dsh":{"bundle":{"patch":"x"}}}"#,
            ),
        ]);
        let warnings = std::cell::RefCell::new(Vec::new());
        let found =
            dsh_prelude::futures::executor::block_on(find_bundle_packages(&files, |message| {
                warnings.borrow_mut().push(message);
            }))
            .unwrap();
        assert_eq!(found, vec!["plugins/a", "single", "tools/group/b"]);
        assert_eq!(
            warnings.into_inner(),
            vec!["workspace glob \"missing\" matches no directory"]
        );
    }
}
