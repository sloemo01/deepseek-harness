//! Environment, version, bundle-import, file-settings, and purge policy ports.

use super::common::*;
use dsh_prelude::{
    anyhow::{anyhow, bail},
    chrono::{DateTime, Datelike, Utc},
    serde::{Deserialize, Serialize},
    serde_json::{self, Map, Value},
};
use std::{
    collections::{BTreeSet, HashSet},
    path::{Path, PathBuf},
};

pub const DESKTOP_BUILD_COMMIT_ENV: &str = "DSH_DESKTOP_BUILD_COMMIT";
pub const DESKTOP_BUILD_DIRTY_ENV: &str = "DSH_DESKTOP_BUILD_DIRTY";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopBuildCommit {
    pub commit: String,
    pub dirty: bool,
}

pub fn read_desktop_build_commit(repository_root: impl AsRef<Path>) -> Result<DesktopBuildCommit> {
    let root = repository_root.as_ref();
    let git = |args: &[&str]| {
        command_stdout("git", args, Some(root)).map(|output| output.trim().to_owned())
    };
    Ok(DesktopBuildCommit {
        commit: git(&["rev-parse", "HEAD"])?,
        dirty: !git(&["status", "--porcelain", "--untracked-files=normal"])?.is_empty(),
    })
}

pub fn resolve_desktop_build_commit(env: &Environment) -> Result<Option<DesktopBuildCommit>> {
    let Some(commit) = env
        .get(DESKTOP_BUILD_COMMIT_ENV)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    if commit.len() != 40
        || !commit
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        bail!("desktop build commit: {DESKTOP_BUILD_COMMIT_ENV} must be a commit hash");
    }
    let dirty_value = env
        .get(DESKTOP_BUILD_DIRTY_ENV)
        .map(|value| value.trim())
        .unwrap_or("");
    if !matches!(dirty_value, "" | "0" | "1") {
        bail!("desktop build commit: {DESKTOP_BUILD_DIRTY_ENV} must be 0 or 1");
    }
    Ok(Some(DesktopBuildCommit {
        commit: commit.to_owned(),
        dirty: dirty_value == "1",
    }))
}

pub fn desktop_build_commit_environment(packaged: &DesktopBuildCommit) -> Environment {
    Environment::from([
        (DESKTOP_BUILD_COMMIT_ENV.to_owned(), packaged.commit.clone()),
        (
            DESKTOP_BUILD_DIRTY_ENV.to_owned(),
            if packaged.dirty { "1" } else { "0" }.to_owned(),
        ),
    ])
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BundleImportPolicy {
    pub packages: BTreeSet<String>,
    pub node_builtins: bool,
}

pub fn import_package_name(specifier: &str) -> String {
    let segments: Vec<_> = specifier.split('/').collect();
    if specifier.starts_with('@') {
        segments
            .iter()
            .take(2)
            .copied()
            .collect::<Vec<_>>()
            .join("/")
    } else {
        segments.first().copied().unwrap_or_default().to_owned()
    }
}

pub fn is_bare_specifier(id: &str) -> bool {
    !id.starts_with('.') && !id.starts_with('\0') && !Path::new(id).is_absolute()
}

const NODE_BUILTINS: &[&str] = &[
    "assert",
    "assert/strict",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "dns/promises",
    "domain",
    "events",
    "fs",
    "fs/promises",
    "http",
    "http2",
    "https",
    "inspector",
    "inspector/promises",
    "module",
    "net",
    "os",
    "path",
    "path/posix",
    "path/win32",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "readline/promises",
    "repl",
    "stream",
    "stream/consumers",
    "stream/promises",
    "stream/web",
    "string_decoder",
    "sys",
    "timers",
    "timers/promises",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "util/types",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

pub fn is_node_builtin(specifier: &str) -> bool {
    let name = specifier.strip_prefix("node:").unwrap_or(specifier);
    NODE_BUILTINS.contains(&name)
}

pub fn unpackaged_imports(imports: &[impl AsRef<str>], policy: &BundleImportPolicy) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut offending = Vec::new();
    for specifier in imports {
        let specifier = specifier.as_ref();
        if policy.node_builtins && is_node_builtin(specifier) {
            continue;
        }
        if policy.packages.contains(&import_package_name(specifier)) {
            continue;
        }
        if seen.insert(specifier.to_owned()) {
            offending.push(specifier.to_owned());
        }
    }
    offending
}

pub fn packaged_imports_allowed(policy: &BundleImportPolicy) -> String {
    format!(
        "{}{}",
        policy
            .packages
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(", "),
        if policy.node_builtins {
            ", and Node builtins"
        } else {
            ""
        }
    )
}

/// Construct the exact diagnostic the rolldown plugin raises from `moduleParsed`.
pub fn packaged_imports_error(
    cwd: impl AsRef<Path>,
    module_id: &str,
    imported_ids: &[impl AsRef<str>],
    dynamically_imported_ids: &[impl AsRef<str>],
    policy: &BundleImportPolicy,
) -> Option<String> {
    let external: Vec<&str> = imported_ids
        .iter()
        .map(AsRef::as_ref)
        .chain(dynamically_imported_ids.iter().map(AsRef::as_ref))
        .filter(|id| is_bare_specifier(id))
        .collect();
    let offending = unpackaged_imports(&external, policy);
    if offending.is_empty() {
        return None;
    }
    let relative = pathdiff(module_id, cwd.as_ref());
    Some(format!(
        "desktop bundle: {} imports {}, which the packaged application does not ship. This bundle may leave only {} as bare imports; anything else must be bundled, which requires its lib/ output to exist before this bundle runs (pnpm run build:lib:host).",
        relative,
        offending.join(", "),
        packaged_imports_allowed(policy)
    ))
}

fn pathdiff(path: &str, cwd: &Path) -> String {
    let path = Path::new(path);
    path.strip_prefix(cwd)
        .map(normalize_slashes)
        .unwrap_or_else(|_| path.to_string_lossy().replace('\\', "/"))
}

pub fn desktop_ci_version(
    environment: &Environment,
    product_version: &str,
    now: DateTime<Utc>,
) -> Result<String> {
    let input = environment.get("PACKAGE_VERSION_MODE").map(String::as_str);
    let mode = match input {
        Some("product") => Some("follow-dsh"),
        Some("auto") => Some("build-number"),
        other => other,
    };
    let selected = match mode {
        Some("default") => Some(
            if environment
                .get("DSH_PACKAGING_PRESET")
                .is_some_and(|value| value == "production")
            {
                "follow-dsh"
            } else {
                "build-number"
            },
        ),
        other => other,
    };
    if let Some(selected) = selected {
        if !["follow-dsh", "build-number", "manual"].contains(&selected) {
            bail!("Invalid version mode");
        }
    }
    let requested = match selected {
        Some("follow-dsh") => Some(product_version.to_owned()),
        Some("build-number") => Some("auto".to_owned()),
        _ => environment
            .get("PACKAGE_BUILD_VERSION")
            .map(|value| value.trim().to_owned()),
    };
    if selected == Some("manual")
        && requested
            .as_deref()
            .is_none_or(|value| value.is_empty() || value == "auto")
    {
        bail!("Manual version mode requires an explicit version");
    }
    let date = format!("{:04}{:02}{:02}", now.year(), now.month(), now.day());
    let example = format!("{}{date}.1", desktop_build_version_prefix(product_version)?);
    let Some(requested) = requested.filter(|value| !value.is_empty()) else {
        bail!(
            "Build version is required: select version_mode=build-number, or use {product_version}, or e.g. {example}"
        );
    };
    let mut candidate = requested;
    if candidate == "auto" {
        for name in ["GITHUB_RUN_NUMBER", "GITHUB_RUN_ATTEMPT"] {
            let value = environment.get(name).map(String::as_str).unwrap_or("");
            if value.is_empty()
                || value.starts_with('0')
                || !value.bytes().all(|byte| byte.is_ascii_digit())
            {
                bail!("{name} must be a positive integer");
            }
        }
        candidate = format!(
            "{}{date}.{}.{}",
            desktop_build_version_prefix(product_version)?,
            environment.get("GITHUB_RUN_NUMBER").unwrap(),
            environment.get("GITHUB_RUN_ATTEMPT").unwrap()
        );
    }
    validate_desktop_build_version(&candidate, product_version).map_err(|_| {
        anyhow!(
            "Invalid build version for this checkout: select version_mode=build-number, or use {product_version}, or e.g. {example}"
        )
    })
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopPurgeConfig {
    #[serde(rename = "zoneId")]
    pub zone_id: String,
    #[serde(rename = "publicUrl")]
    pub public_url: String,
    #[serde(skip)]
    pub secret_id: String,
    #[serde(skip)]
    pub secret_key: String,
}

#[derive(Debug)]
pub struct DesktopPurgeError(pub String);

impl std::fmt::Display for DesktopPurgeError {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.0)
    }
}

impl std::error::Error for DesktopPurgeError {}

pub fn resolve_desktop_purge_config(
    env: &Environment,
    target: DesktopTargetName,
    public_url: Option<&str>,
) -> Result<DesktopPurgeConfig> {
    if resolve_desktop_auto_update_environment(env)? != UpdateEnvironment::Production {
        bail!("desktop purge: production is required");
    }
    let platform = target.platform();
    let update = resolve_desktop_upload_config(env, &platform.platform, &platform.arch)?;
    let zone_id = required_environment_value(env, "DOWNLOAD_PROD_EO_ZONE_ID")?;
    if !zone_id.starts_with("zone-")
        || zone_id.len() <= 5
        || !zone_id[5..]
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    {
        bail!("desktop purge: DOWNLOAD_PROD_EO_ZONE_ID must name one EO zone");
    }
    Ok(DesktopPurgeConfig {
        zone_id: zone_id.to_owned(),
        public_url: public_url.map(str::to_owned).unwrap_or(format!(
            "{}/desktop/{}",
            update
                .origin
                .split("/desktop/")
                .next()
                .unwrap_or(&update.origin),
            desktop_latest_installer_filename(target)?
        )),
        secret_id: required_environment_value(env, &update.secret_id_env_name)?.to_owned(),
        secret_key: required_environment_value(env, &update.secret_key_env_name)?.to_owned(),
    })
}

fn purge_safe_field(value: Option<&str>, config: &DesktopPurgeConfig) -> Option<String> {
    let value = value?;
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
        || value.contains(&config.secret_id)
        || value.contains(&config.secret_key)
    {
        return None;
    }
    Some(value.to_owned())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PurgeTaskResponse {
    #[serde(rename = "JobId")]
    pub job_id: Option<String>,
    #[serde(rename = "FailedList")]
    pub failed_list: Option<Vec<Value>>,
}

/// Validate the EdgeOne response exactly as the script does. Network transport
/// remains caller-owned so credentials are never ambiently loaded or logged.
pub fn finish_desktop_purge(
    config: &DesktopPurgeConfig,
    response: &PurgeTaskResponse,
) -> Result<String> {
    if response
        .failed_list
        .as_ref()
        .is_some_and(|failed| !failed.is_empty())
    {
        bail!("desktop purge: EO rejected the URL; inspect EO before submitting again.");
    }
    let Some(job_id) = purge_safe_field(response.job_id.as_deref(), config) else {
        bail!(
            "desktop purge: EO returned no task ID; check EO task history before submitting again."
        );
    };
    Ok(format!(
        "desktop purge: submitted {}; task {job_id}. Cache completion is not checked.\n",
        config.public_url
    ))
}

pub fn desktop_purge_submission_error(code: Option<&str>, config: &DesktopPurgeConfig) -> String {
    format!(
        "desktop purge: submission not confirmed ({}); check EO task history and teo:CreatePurgeTask permission before submitting again.",
        purge_safe_field(code, config).unwrap_or_else(|| "request failed".to_owned())
    )
}

const FILE_SETTINGS: &[&str] = &[
    "DSH_DESKTOP_WINDOWS_CER_FILE",
    "DSH_DESKTOP_WINDOWS_SIGNTOOL",
    "APPLE_API_KEY",
    "APPLE_KEYCHAIN",
    "CSC_LINK",
];

pub fn read_desktop_package_settings(
    path: impl AsRef<Path>,
    accepts: impl Fn(&str) -> bool,
) -> Result<Environment> {
    let path = path.as_ref();
    let contents = std::fs::read_to_string(path).map_err(|_| {
        anyhow!(
            "desktop package: cannot read {}; copy {}.example and fill in the local settings",
            path.display(),
            path.display()
        )
    })?;
    let mut settings = parse_env(&contents).map_err(|_| {
        anyhow!(
            "desktop package: invalid dotenv syntax in {}",
            path.display()
        )
    })?;
    for (name, value) in &settings {
        if !accepts(name) {
            bail!(
                "desktop package: unsupported setting {name} in {}; use the platform template",
                path.display()
            );
        }
        if value.contains('\0') {
            bail!("desktop package: {name} cannot contain a NUL character");
        }
    }
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    for name in FILE_SETTINGS {
        if let Some(value) = settings.get(*name).cloned() {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                let candidate = PathBuf::from(trimmed);
                settings.insert(
                    (*name).to_owned(),
                    if candidate.is_absolute() {
                        candidate
                    } else {
                        directory.join(candidate)
                    }
                    .to_string_lossy()
                    .into_owned(),
                );
            }
        }
    }
    Ok(settings)
}

fn policy_origin(value: &str, name: &str) -> Result<String> {
    let parsed = url::Url::parse(value)
        .map_err(|_| anyhow!("desktop package: {name} requires an HTTPS origin"))?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        bail!(
            "desktop package: {name} requires an HTTPS origin without credentials, path, query, or fragment"
        );
    }
    Ok(parsed.origin().ascii_serialization())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopPolicyEnvironment {
    pub origin: String,
    #[serde(rename = "allowedPageOrigins")]
    pub allowed_page_origins: Vec<String>,
    #[serde(rename = "allowedAuthOrigins", skip_serializing_if = "Option::is_none")]
    pub allowed_auth_origins: Option<Vec<String>>,
    pub authentication: String,
    #[serde(flatten)]
    pub options: Map<String, Value>,
}

pub fn resolve_desktop_policy_environment(
    environment: &Environment,
) -> Result<DesktopPolicyEnvironment> {
    let deployment = resolve_desktop_auto_update_environment(environment)?;
    let name = if deployment == UpdateEnvironment::Test {
        "DSH_DESKTOP_MANDATORY_UPDATE_TEST_ORIGIN"
    } else {
        "DSH_DESKTOP_MANDATORY_UPDATE_PROD_ORIGIN"
    };
    let selected = policy_origin(
        environment.get(name).map(String::as_str).unwrap_or(""),
        name,
    )?;
    let mut settings = Map::new();
    if let Some(config) = environment.get("DSH_DESKTOP_MANDATORY_UPDATE_CONFIG") {
        let value: Value = serde_json::from_str(config).map_err(|_| {
            anyhow!("desktop package: DSH_DESKTOP_MANDATORY_UPDATE_CONFIG must be valid JSON")
        })?;
        let object = value.as_object().filter(|_| !value.is_array()).ok_or_else(|| {
            anyhow!("desktop package: policy options must be an object without origin or authentication; use the deployment origin settings")
        })?;
        if object.contains_key("origin") || object.contains_key("authentication") {
            bail!(
                "desktop package: policy options must be an object without origin or authentication; use the deployment origin settings"
            );
        }
        settings = object.clone();
    }
    let pages_value = settings
        .remove("allowedPageOrigins")
        .unwrap_or_else(|| Value::Array(vec![Value::String(selected.clone())]));
    let pages = pages_value
        .as_array()
        .filter(|pages| !pages.is_empty())
        .ok_or_else(|| anyhow!("desktop package: allowedPageOrigins must be a nonempty array"))?;
    let auth_value = settings.remove("allowedAuthOrigins");
    if deployment == UpdateEnvironment::Test
        && auth_value
            .as_ref()
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
    {
        bail!("desktop package: test policy requires nonempty allowedAuthOrigins");
    }
    if deployment == UpdateEnvironment::Production && auth_value.is_some() {
        bail!("desktop package: production policy must not configure allowedAuthOrigins");
    }
    let parse_origins = |value: &Value, label: &str| -> Result<Vec<String>> {
        value
            .as_array()
            .ok_or_else(|| anyhow!("desktop package: {label} must be a nonempty array"))?
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(|value| policy_origin(value, label))
                    .unwrap_or_else(|| {
                        Err(anyhow!("desktop package: {label} requires an HTTPS origin"))
                    })
            })
            .collect()
    };
    Ok(DesktopPolicyEnvironment {
        origin: selected,
        allowed_page_origins: parse_origins(&Value::Array(pages.clone()), "allowedPageOrigins")?,
        allowed_auth_origins: if deployment == UpdateEnvironment::Test {
            Some(parse_origins(
                auth_value.as_ref().unwrap(),
                "allowedAuthOrigins",
            )?)
        } else {
            None
        },
        authentication: if deployment == UpdateEnvironment::Test {
            "feishu-test"
        } else {
            "anonymous"
        }
        .to_owned(),
        options: settings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_names_and_policy() {
        assert_eq!(import_package_name("@scope/name/sub"), "@scope/name");
        assert_eq!(import_package_name("react/jsx-runtime"), "react");
        let policy = BundleImportPolicy {
            packages: BTreeSet::from(["react".to_owned()]),
            node_builtins: true,
        };
        assert_eq!(
            unpackaged_imports(&["react/jsx-runtime", "fs", "missing", "missing"], &policy),
            vec!["missing"]
        );
    }

    #[test]
    fn build_commit_environment_round_trip() {
        let commit = DesktopBuildCommit {
            commit: "a".repeat(40),
            dirty: true,
        };
        let env = desktop_build_commit_environment(&commit);
        assert_eq!(resolve_desktop_build_commit(&env).unwrap(), Some(commit));
    }
}
