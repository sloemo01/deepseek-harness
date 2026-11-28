//! Profile-specific annotation of index plugins: installation status, compatibility with the
//! running DSH, default version selection, and update eligibility.
//!
//! Ported from the free functions of `packages/boot/plugin-market/src/index.ts` and
//! `packages/boot/app-boot/src/plugin-compatibility.ts` (`evaluatePluginCompatibility`), plus the
//! `pinnedGitOrigin`/`sshGitSpec` origin comparison of `@deepseek-ai/dsh-plugin-manager`.

use std::collections::BTreeMap;

use crate::units::u099b::index_format::market_install_target;
use crate::units::u099b::npmsemver;
use crate::units::u099b::types::{
    MarketCompatibility, MarketInstallation, MarketInstallationStatus, MarketListingEntry,
    MarketListingVersion, MarketPlugin, MarketSource, MarketVersion,
};

/// The bundle facts `pluginManager.listBundles` reports that the market annotation reads.
#[derive(Debug, Clone, PartialEq)]
pub struct BundleInfo {
    /// Package name.
    pub name: String,
    /// Installed version, when known.
    pub version: Option<String>,
    /// Whether the bundle is installed in the profile.
    pub installed: bool,
    /// Availability class; `installation` bundles are listed before they are installed.
    pub availability: Option<String>,
    /// Update channel; `git` bundles update only within their origin repository directory.
    pub update: Option<String>,
    /// Install spec the bundle came from.
    pub source: Option<String>,
}

/// Unmet dsh requirements and the exact plugin/runtime exemption decision.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginCompatibilityIssue {
    /// Plugin name.
    pub name: String,
    /// Plugin version.
    pub version: String,
    /// Running dsh version.
    pub runtime_version: String,
    /// Only requirements the running dsh version does not satisfy.
    pub requirements: BTreeMap<String, String>,
    /// Whether the exact-version exemption is active.
    pub exempted: bool,
}

fn satisfies(runtime_version: &str, range: &str) -> bool {
    !range.trim().is_empty() && npmsemver::satisfies_include_prerelease(runtime_version, range)
}

/// Evaluate the plugin's dsh requirements against the runtime.
///
/// An own `engines.dsh` range decides alone and peerDependencies are ignored; otherwise every
/// `@deepseek-ai/dsh` or `@deepseek-ai/dsh-*` peer must match. Prereleases participate in ranges.
/// For peers only, `workspace:^`, `workspace:~`, and `workspace:*` refer to the current runtime.
///
/// The manifest is the subset the market constructs: `name`, `version`, and optionally
/// `engines.dsh`.
pub fn evaluate_plugin_compatibility(
    name: &str,
    version: &str,
    engines_dsh: Option<&str>,
    peer_dependencies: Option<&BTreeMap<String, String>>,
    exemptions: &BTreeMap<String, Vec<String>>,
    runtime_version: &str,
) -> Option<PluginCompatibilityIssue> {
    let mut requirements = BTreeMap::new();
    if let Some(range) = engines_dsh {
        if !satisfies(runtime_version, range) {
            requirements.insert("engines.dsh".to_string(), range.to_string());
        }
    } else if let Some(peers) = peer_dependencies {
        for (peer, range) in peers {
            if peer != "@deepseek-ai/dsh" && !peer.starts_with("@deepseek-ai/dsh-") {
                continue;
            }
            let requirement = if matches!(
                range.as_str(),
                "workspace:^" | "workspace:~" | "workspace:*"
            ) {
                runtime_version
            } else {
                range.as_str()
            };
            if !satisfies(runtime_version, requirement) {
                requirements.insert(peer.clone(), range.clone());
            }
        }
    }
    if requirements.is_empty() {
        return None;
    }
    let key = format!("{name}@{version}");
    let exempted = exemptions
        .get(&key)
        .is_some_and(|versions| versions.iter().any(|v| v == runtime_version));
    Some(PluginCompatibilityIssue {
        name: name.to_string(),
        version: version.to_string(),
        runtime_version: runtime_version.to_string(),
        requirements,
        exempted,
    })
}

use std::sync::LazyLock;

use regex::Regex;

static GIT_SHORTHAND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:github|gitlab|bitbucket|gist):").unwrap());
static GIT_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^git(?:\+[a-z]+)?://|^git@[^:]+:").unwrap());
static HOSTED_REPOSITORY_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^https?://[^/]+/[^/]+/[^/#]+(?:\.git)?(?:#.*)?$").unwrap());
static TARBALL_SPEC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.(?:tgz|tar\.gz)(?:#.*)?$").unwrap());
static FULL_COMMIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{40}$").unwrap());

fn git_shorthand_host(name: &str) -> Option<&'static str> {
    match name.to_lowercase().as_str() {
        "github" => Some("github.com"),
        "gitlab" => Some("gitlab.com"),
        "bitbucket" => Some("bitbucket.org"),
        "gist" => Some("gist.github.com"),
        _ => None,
    }
}

/// Whether a spec is a Git spec in any of pnpm's forms, mirroring `parseInstallSpec`'s detection.
fn is_git_spec(spec: &str) -> bool {
    (GIT_SHORTHAND.is_match(spec) || GIT_URL.is_match(spec) || HOSTED_REPOSITORY_URL.is_match(spec))
        && !TARBALL_SPEC.is_match(spec)
}

/// Where a Git spec pinned to a full commit installs from.
///
/// Ported from `pinnedGitOrigin` of `packages/boot/plugin-manager/src/install-spec.ts`: the lower-case
/// host and the repository path, without transport, user, or `.git`, then `#` and the `path:` directory.
pub fn pinned_git_origin(spec: &str) -> Option<String> {
    // parseInstallSpec admits the spec as a git spec; a non-git spec names no origin.
    let trimmed = spec.trim();
    if trimmed.is_empty() || !is_git_spec(trimmed) {
        return None;
    }
    let hash = trimmed.find('#')?;
    let fragment = &trimmed[hash + 1..];
    let parameters: Vec<&str> = fragment.split('&').collect();
    let paths: Vec<&str> = parameters
        .iter()
        .copied()
        .filter(|part| part.starts_with("path:"))
        .collect();
    let others: Vec<&str> = parameters
        .iter()
        .copied()
        .filter(|part| !part.starts_with("path:"))
        .collect();
    // pnpm reads the last of repeated parameters, so a spec that repeats one names no single origin.
    if paths.len() > 1 || others.len() != 1 || !FULL_COMMIT.is_match(others[0]) {
        return None;
    }
    let path = paths
        .first()
        .map(|part| part["path:".len()..].trim_matches('/').to_string())
        .unwrap_or_default();
    static SHORTHAND_PREFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(github|gitlab|bitbucket|gist):").unwrap());
    static GIT_PLUS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^git\+").unwrap());
    static SCHEME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.-]*://").unwrap());
    static USER_INFO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^@/]+@").unwrap());
    static TRAILING_SLASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/+$").unwrap());
    static DOT_GIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.git$").unwrap());
    let mut location = trimmed[..hash].to_string();
    if let Some(captures) = SHORTHAND_PREFIX.captures(&location) {
        let host = git_shorthand_host(&captures[1]).unwrap_or("");
        location = format!("{host}/{}", &location[captures[0].len()..]);
    }
    location = GIT_PLUS.replace(&location, "").to_string();
    location = SCHEME.replace(&location, "").to_string();
    location = USER_INFO.replace(&location, "").to_string();
    // scp-like `host:path` becomes `host/path`, except a numeric port colon.
    if let Some(colon) = location.find(':') {
        let before_slash = location.find('/').is_none_or(|slash| colon < slash);
        let after = location[colon + 1..].chars().next();
        if before_slash && after.is_some_and(|c| !c.is_ascii_digit()) {
            location = format!("{}/{}", &location[..colon], &location[colon + 1..]);
        }
    }
    location = TRAILING_SLASHES.replace(&location, "").to_string();
    location = DOT_GIT.replace(&location, "").to_string();
    // Lower-case the first `/`-separated segment, the host.
    if let Some(slash) = location.find('/') {
        location = format!("{}{}", location[..slash].to_lowercase(), &location[slash..]);
    } else {
        location = location.to_lowercase();
    }
    Some(format!("{location}#{path}"))
}

fn compatibility_of(
    name: &str,
    version: &MarketVersion,
    exemptions: &BTreeMap<String, Vec<String>>,
    runtime_version: &str,
) -> MarketCompatibility {
    let issue = evaluate_plugin_compatibility(
        name,
        &version.version,
        version.engines.dsh.as_deref(),
        None,
        exemptions,
        runtime_version,
    );
    match issue {
        None => MarketCompatibility::Compatible,
        Some(issue) => MarketCompatibility::Incompatible {
            runtime_version: issue.runtime_version,
            requirements: issue.requirements,
            exempted: issue.exempted,
        },
    }
}

fn installation_of(bundle: Option<&BundleInfo>, version: &str) -> MarketInstallation {
    // An on-demand catalog entry is listed before the profile installs it.
    let Some(bundle) = bundle else {
        return MarketInstallation {
            status: MarketInstallationStatus::NotInstalled,
            installed_version: None,
        };
    };
    if !bundle.installed && bundle.availability.as_deref() != Some("installation") {
        return MarketInstallation {
            status: MarketInstallationStatus::NotInstalled,
            installed_version: None,
        };
    }
    if !bundle.installed {
        return MarketInstallation {
            status: MarketInstallationStatus::Provided,
            installed_version: bundle.version.clone(),
        };
    }
    let Some(installed) = bundle.version.clone() else {
        return MarketInstallation {
            status: MarketInstallationStatus::DifferentVersion,
            installed_version: None,
        };
    };
    if installed == version {
        return MarketInstallation {
            status: MarketInstallationStatus::Installed,
            installed_version: Some(installed),
        };
    }
    let newer = npmsemver::valid(&installed) && npmsemver::gt(version, &installed);
    MarketInstallation {
        status: if newer {
            MarketInstallationStatus::UpdateAvailable
        } else {
            MarketInstallationStatus::DifferentVersion
        },
        installed_version: Some(installed),
    }
}

/// Annotate one plugin with the profile's bundles and exemptions.
///
/// Ported from `listingOf` of `packages/boot/plugin-market/src/index.ts`.
pub fn listing_of(
    plugin: &MarketPlugin,
    bundles: &[BundleInfo],
    exemptions: &BTreeMap<String, Vec<String>>,
    runtime_version: &str,
) -> MarketListingEntry {
    let bundle = bundles
        .iter()
        .find(|candidate| candidate.name == plugin.name);
    // A Git copy updates only to another commit of the repository directory it came from.
    let origin = match bundle {
        Some(bundle) if bundle.update.as_deref() == Some("git") => {
            bundle.source.as_deref().and_then(pinned_git_origin)
        }
        _ => None,
    };
    let installed_version = bundle.and_then(|bundle| bundle.version.clone());
    let versions: Vec<MarketListingVersion> = plugin
        .versions
        .iter()
        .map(|version| {
            let install = market_install_target(&plugin.name, &version.version, &version.source);
            let update = match (&origin, &installed_version) {
                (Some(origin), Some(installed)) => {
                    npmsemver::gt(&version.version, installed)
                        && pinned_git_origin(&install.spec).as_ref() == Some(origin)
                }
                _ => false,
            };
            MarketListingVersion {
                version: version.clone(),
                install,
                compatibility: compatibility_of(&plugin.name, version, exemptions, runtime_version),
                update,
            }
        })
        .collect();
    let compatible: Vec<&MarketListingVersion> = versions
        .iter()
        .filter(|version| version.compatibility.is_compatible())
        .collect();
    let stable = plugin
        .versions
        .iter()
        .any(|version| !npmsemver::has_prerelease(&version.version));
    let default_version = compatible
        .iter()
        .find(|version| !stable || !npmsemver::has_prerelease(&version.version.version))
        .map(|version| version.version.version.clone());
    // parseMarketIndex guarantees a non-empty version list.
    let measured = default_version
        .clone()
        .or_else(|| {
            versions
                .first()
                .map(|version| version.version.version.clone())
        })
        .unwrap_or_default();
    MarketListingEntry {
        plugin: plugin.clone(),
        versions,
        default_version,
        installation: installation_of(bundle, &measured),
    }
}

/// The Git repository fields an install spec pins, for update comparison.
pub fn git_source_parts(source: &MarketSource) -> Option<(&str, &str, Option<&str>)> {
    match source {
        MarketSource::Git { url, commit, path } => Some((url, commit, path.as_deref())),
        _ => None,
    }
}
