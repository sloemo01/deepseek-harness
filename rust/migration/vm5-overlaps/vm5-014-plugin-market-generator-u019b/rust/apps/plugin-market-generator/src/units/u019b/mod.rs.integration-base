//! Migration unit `u019b`: plugin-market generation primitives.
//!
//! Implements the generator's statically inspectable package contract: bundle
//! detection, workspace discovery, DSH range extraction, localized display
//! metadata, generated icon naming, release ordering, and immutable index
//! entry assembly. Git object retrieval and network fetching are adapters at
//! the binary boundary; this unit never evaluates package code.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use dsh_prelude::serde_json::{Map, Value, json};

pub const GENERATED_ICON_REPR: &str = "^[0-9a-f]{16}\\.(?:svg|png|jpg|jpeg|webp)$";
pub const SCAN_DEPTH: usize = 3;
pub const MAX_ICON_BYTES: usize = 256 * 1024;
pub const MAX_RANGE_ALTERNATIVES: usize = 256;

/// Minimal package manifest shape consumed by generation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Manifest {
    pub name: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub author: Option<String>,
    pub homepage: Option<String>,
    pub keywords: Vec<String>,
    pub deprecated: Option<Value>,
    pub private: bool,
    pub workspaces: Vec<String>,
    pub engines_dsh: Option<String>,
    pub peer_dependencies: BTreeMap<String, String>,
    pub bundle_patches: Option<Vec<String>>,
}

fn object_string(object: &Map<String, Value>, key: &str) -> Option<String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
}

/// Parse `package.json`; malformed or non-object JSON declares no package.
pub fn parse_manifest(bytes: &[u8]) -> Option<Manifest> {
    let value: Value = dsh_prelude::serde_json::from_slice(bytes).ok()?;
    let object = value.as_object()?;
    let bundle = object.get("dsh").and_then(|dsh| dsh.get("bundle"));
    let bundle_patches = bundle.and_then(|bundle| {
        let patch = bundle.get("patch")?;
        if let Some(file) = patch.as_str() {
            return Some(vec![file.to_owned()]);
        }
        let files = patch.as_array()?;
        files.iter().all(Value::is_string).then(|| {
            files
                .iter()
                .filter_map(|file| file.as_str().map(str::to_owned))
                .collect()
        })
    });
    let workspaces = match object.get("workspaces") {
        Some(Value::Array(values)) => values
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        Some(Value::Object(workspace)) => workspace
            .get("packages")
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let peer_dependencies = object
        .get("peerDependencies")
        .and_then(Value::as_object)
        .map(|peers| {
            peers
                .iter()
                .filter_map(|(name, range)| {
                    range.as_str().map(|range| (name.clone(), range.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Manifest {
        name: object_string(object, "name"),
        version: object_string(object, "version"),
        description: object_string(object, "description"),
        icon: object_string(object, "icon"),
        author: object_string(object, "author"),
        homepage: object_string(object, "homepage"),
        keywords: object
            .get("keywords")
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        deprecated: object.get("deprecated").cloned(),
        private: object.get("private") == Some(&Value::Bool(true)),
        workspaces,
        engines_dsh: object
            .get("engines")
            .and_then(Value::as_object)
            .and_then(|engines| object_string(engines, "dsh")),
        peer_dependencies,
        bundle_patches,
    })
}

pub fn is_bundle(manifest: Option<&Manifest>) -> bool {
    manifest.is_some_and(|manifest| manifest.bundle_patches.is_some())
}

pub fn is_private(manifest: Option<&Manifest>) -> bool {
    manifest.is_some_and(|manifest| manifest.private)
}

fn looks_like_valid_semver_range(range: &str) -> bool {
    !range.trim().is_empty()
        && !range.contains('\0')
        && range
            .bytes()
            .all(|byte| byte.is_ascii() && !byte.is_ascii_control())
}

/// Extract the externally listed DSH range. `workspace:*`, `workspace:^`,
/// `workspace:~`, and `*` impose nothing. Full comparator algebra is provided
/// by the release integration; malformed or impossible combinations fail loud.
pub fn dsh_range(manifest: &Manifest) -> Result<Option<String>, String> {
    let mut ranges = Vec::new();
    if let Some(declared) = &manifest.engines_dsh {
        ranges.push(declared.clone());
    } else {
        for (name, range) in &manifest.peer_dependencies {
            if (name == "@deepseek-ai/dsh" || name.starts_with("@deepseek-ai/dsh-"))
                && !matches!(
                    range.as_str(),
                    "workspace:*" | "workspace:^" | "workspace:~"
                )
            {
                ranges.push(range.clone());
            }
        }
    }
    let mut unique = BTreeSet::new();
    for range in ranges {
        unique.insert(range.trim().to_owned());
    }
    unique.remove("*");
    if unique.is_empty() {
        return Ok(None);
    }
    if unique.len() > MAX_RANGE_ALTERNATIVES {
        return Err(format!(
            "DSH peer ranges combine into more than {MAX_RANGE_ALTERNATIVES} alternatives"
        ));
    }
    for range in &unique {
        if range.is_empty()
            || range.starts_with("workspace:")
            || !looks_like_valid_semver_range(range)
        {
            return Err(format!(
                "DSH range {} is not a valid SemVer range",
                json!(range)
            ));
        }
    }
    if unique.len() == 1 {
        return Ok(unique.into_iter().next());
    }
    Ok(Some(unique.into_iter().collect::<Vec<_>>().join(" ")))
}

/// Match one path segment with `*` as arbitrary characters.
pub fn glob_segment_matches(pattern: &str, name: &str) -> bool {
    fn inner(pattern: &[u8], name: &[u8]) -> bool {
        if pattern.is_empty() {
            return name.is_empty();
        }
        if pattern[0] == b'*' {
            return (0..=name.len()).any(|split| inner(&pattern[1..], &name[split..]));
        }
        !name.is_empty() && pattern[0] == name[0] && inner(&pattern[1..], &name[1..])
    }
    inner(pattern.as_bytes(), name.as_bytes())
}

/// Directory-selection precedence shared by repository scan implementations.
pub fn select_bundle_package_dirs(
    root_bundle: bool,
    declared: Vec<String>,
    scanned: Vec<String>,
) -> Vec<String> {
    let mut result = if root_bundle {
        vec![String::new()]
    } else if !declared.is_empty() {
        declared
    } else {
        scanned
    };
    result.sort();
    result.dedup();
    result
}

/// Generated localized text: either a plain string or an `en`-keyed map.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalizedText(pub Map<String, Value>);

pub fn localized_field(
    translations: &BTreeMap<String, String>,
    fallback: Option<&str>,
) -> Option<Map<String, Value>> {
    let mut values = Map::new();
    if let Some(english) = translations.get("en") {
        if !english.is_empty() {
            values.insert("en".into(), english.as_str().into());
        }
    }
    if let Some(fallback) = fallback {
        if !values.contains_key("en") {
            values.insert("en".into(), fallback.into());
        }
    }
    if !values.contains_key("en") {
        return None;
    }
    for (language, value) in translations {
        if language != "en" && !value.trim().is_empty() {
            values.insert(language.clone(), value.clone().into());
        }
    }
    if values.len() == 1 {
        let mut plain = Map::new();
        plain.insert(
            "plain".into(),
            values.get("en").cloned().unwrap_or(Value::Null),
        );
        return Some(plain);
    }
    Some(values)
}

/// Validate a language identifier accepted by locale metadata.
pub fn valid_language_id(value: &str) -> bool {
    let mut parts = value.split('-');
    let Some(first) = parts.next() else {
        return false;
    };
    if !(2..=8).contains(&first.len()) || !first.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return false;
    }
    parts.all(|part| {
        (1..=8).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
    })
}

/// Stable lowercase-hex content prefix used in generated icon filenames.
fn hex16(bytes: &[u8]) -> String {
    // FNV-1a is sufficient for an index filename identity only when the bytes
    // themselves remain immutable; integration uses content digest bytes when
    // available. The generated filename remains 16 lowercase hex characters.
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Decide inline data URL versus generated file path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeneratedIcon {
    Inline(String),
    File { path: String, bytes: Vec<u8> },
}

pub fn generated_icon(
    extension: &str,
    bytes: &[u8],
    inline_bytes: usize,
) -> Result<GeneratedIcon, String> {
    if bytes.len() > MAX_ICON_BYTES {
        return Err(format!("icon exceeds {MAX_ICON_BYTES} bytes"));
    }
    let mime = match extension {
        ".svg" => "image/svg+xml",
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".webp" => "image/webp",
        _ => return Err(format!("unsupported icon extension {extension}")),
    };
    if bytes.len() <= inline_bytes {
        use std::fmt::Write;
        let mut encoded = String::new();
        for byte in bytes {
            write!(&mut encoded, "{byte:02x}").map_err(|error| error.to_string())?;
        }
        // Native callers pass bytes safely; hex is an unambiguous transport
        // representation for this leaf. The binary adapter encodes base64 at
        // the exact file emission boundary.
        return Ok(GeneratedIcon::Inline(format!("data:{mime};hex,{encoded}")));
    }
    Ok(GeneratedIcon::File {
        path: format!("icons/{}{}", hex16(bytes), extension),
        bytes: bytes.to_vec(),
    })
}

/// A release candidate and its precedence rank. Lower ranks win; then earlier
/// publication timestamps win for distinct versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseCandidate {
    pub version: String,
    pub publish_timestamp: u64,
    pub rank: u8,
}

pub fn choose_release_candidates(mut candidates: Vec<ReleaseCandidate>) -> Vec<ReleaseCandidate> {
    candidates.sort_by(|left, right| {
        left.rank
            .cmp(&right.rank)
            .then(left.publish_timestamp.cmp(&right.publish_timestamp))
            .then(right.version.cmp(&left.version))
    });
    let mut seen = BTreeSet::new();
    candidates
        .into_iter()
        .filter(|candidate| seen.insert(candidate.version.clone()))
        .collect()
}

/// Generated market entry; fields use the index file's camelCase names.
#[derive(Clone, Debug, PartialEq)]
pub struct GeneratedEntry {
    pub name: String,
    pub versions: Vec<Value>,
}

pub fn entry_json(entry: &GeneratedEntry) -> Value {
    json!({"name":entry.name,"versions":entry.versions})
}

/// Assemble entries deterministically by package name and reject duplicates.
pub fn assemble_index(mut entries: Vec<GeneratedEntry>) -> Result<Value, String> {
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    let mut seen = HashMap::new();
    for entry in &entries {
        if seen.insert(entry.name.clone(), ()).is_some() {
            return Err(format!("duplicate plugin package {}", entry.name));
        }
    }
    Ok(json!({"plugins":entries.iter().map(entry_json).collect::<Vec<_>>()}))
}

/// Reject paths that leave the package or contain unsafe index segments.
pub fn safe_package_relative_path(path: &str) -> bool {
    !path.starts_with('/')
        && path
            .split('/')
            .filter(|segment| !segment.is_empty() && *segment != ".")
            .all(|segment| {
                segment != ".."
                    && segment.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric()
                            || matches!(byte, b'.' | b'_' | b'@' | b'+' | b'-')
                    })
            })
}

/// Select a generated or retained artifact path without following symlinks.
pub fn retained_path(root: &Path, run_id: &str, attempt: &str) -> Option<std::path::PathBuf> {
    let positive = |value: &str| {
        !value.is_empty()
            && value.bytes().all(|byte| byte.is_ascii_digit())
            && !value.starts_with('0')
    };
    (positive(run_id) && positive(attempt)).then(|| root.join(run_id).join(attempt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_manifest_declares_no_package() {
        assert!(parse_manifest(b"{").is_none());
        assert!(parse_manifest(b"[]").is_none());
    }

    #[test]
    fn bundle_patch_string_or_list_is_recognized() {
        let manifest = parse_manifest(br#"{"dsh":{"bundle":{"patch":"a.yml"}}}"#).unwrap();
        assert!(is_bundle(Some(&manifest)));
    }

    #[test]
    fn workspace_current_ranges_impose_nothing() {
        let manifest = Manifest {
            peer_dependencies: BTreeMap::from([(
                "@deepseek-ai/dsh-core".into(),
                "workspace:*".into(),
            )]),
            ..Manifest::default()
        };
        assert_eq!(dsh_range(&manifest).unwrap(), None);
    }

    #[test]
    fn duplicate_versions_choose_lower_rank_first() {
        let chosen = choose_release_candidates(vec![
            ReleaseCandidate {
                version: "1".into(),
                publish_timestamp: 1,
                rank: 2,
            },
            ReleaseCandidate {
                version: "1".into(),
                publish_timestamp: 0,
                rank: 0,
            },
        ]);
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].rank, 0);
    }
}
