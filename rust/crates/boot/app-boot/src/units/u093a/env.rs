//! Layered `.env` discovery with the TypeScript launcher's bootstrap policy.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Exact names no discovered file may set.
pub const BOOTSTRAP_NAMES: &[&str] = &[
    "PATH",
    "HOME",
    "USERPROFILE",
    "SHELL",
    "NODE_OPTIONS",
    "NODE_PATH",
    "NODE_EXTRA_CA_CERTS",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "BASH_ENV",
    "ENV",
    "SHELLOPTS",
    "BASHOPTS",
    "PERL5OPT",
    "PERL5LIB",
    "PYTHONSTARTUP",
    "PYTHONPATH",
    "RUBYOPT",
    "RUBYLIB",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "PYTHONHOME",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_EXTERNAL_DIFF",
    "GIT_PAGER",
    "GIT_EDITOR",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_COUNT",
    "EDITOR",
    "VISUAL",
    "PAGER",
    "BROWSER",
    "DEEPSEEK_BASE_URL",
    "DEEPSEEK_SEARCH_BASE_URL",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "NODE_TLS_REJECT_UNAUTHORIZED",
];

/// Name prefixes no discovered file may set.
pub const BOOTSTRAP_PREFIXES: &[&str] = &["DSH_", "XDG_", "DYLD_", "BASH_FUNC_"];

const HOME_LAYER_PROXY_NAMES: &[&str] = &["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"];
const HOME_LAYER_ENDPOINT_NAMES: &[&str] = &["DEEPSEEK_BASE_URL", "DEEPSEEK_SEARCH_BASE_URL"];

/// Whether the Harness-home `.env` alone may set this bootstrap-only name.
pub fn is_home_layer_route_name(name: &str) -> bool {
    HOME_LAYER_PROXY_NAMES.contains(&name.to_ascii_uppercase().as_str())
        || HOME_LAYER_ENDPOINT_NAMES.contains(&name)
}

/// Whether a variable may come only from the inherited process environment.
pub fn is_bootstrap_only(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    BOOTSTRAP_NAMES.contains(&upper.as_str())
        || BOOTSTRAP_PREFIXES
            .iter()
            .any(|prefix| upper.starts_with(prefix))
}

/// Parse dotenv content using Node `util.parseEnv`'s externally visible subset.
///
/// Supports blank lines, comments, optional `export`, single/double/backtick
/// quoted values, `\n`, `\r`, `\t`, `\\`, `\"`, `\'`, and `\`` escapes in
/// double-quoted values, and comments after unquoted values. Malformed lines
/// are ignored rather than producing partial key/value pairs.
pub fn parse_env(content: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut logical = String::new();
    let mut chars = content.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{feff}' && logical.is_empty() {
            continue;
        }
        logical.push(ch);
        if ch == '\n' {
            parse_env_line(&logical, &mut out);
            logical.clear();
        }
    }
    if !logical.is_empty() {
        parse_env_line(&logical, &mut out);
    }
    out
}

fn parse_env_line(line: &str, out: &mut BTreeMap<String, String>) {
    let trimmed = line.trim_end_matches(['\r', '\n']).trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return;
    }
    let body = trimmed.strip_prefix("export").map_or(trimmed, |rest| {
        if rest.starts_with(char::is_whitespace) {
            rest.trim_start()
        } else {
            trimmed
        }
    });
    let Some(equal) = body.find('=') else { return };
    let name = body[..equal].trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return;
    }
    let mut value = body[equal + 1..].trim_start().to_owned();
    if value.starts_with('"') || value.starts_with('\'') || value.starts_with('`') {
        let quote = value.as_bytes()[0] as char;
        let mut parsed = String::new();
        let mut escaped = false;
        let mut closed = false;
        for ch in value[1..].chars() {
            if escaped {
                parsed.push(match (quote, ch) {
                    ('"', 'n') => '\n',
                    ('"', 'r') => '\r',
                    ('"', 't') => '\t',
                    (_, ch) => ch,
                });
                escaped = false;
            } else if ch == '\\' && quote != '\'' {
                escaped = true;
            } else if ch == quote {
                closed = true;
                break;
            } else {
                parsed.push(ch);
            }
        }
        if escaped {
            parsed.push('\\');
        }
        if closed {
            value = parsed;
        }
    } else {
        // dotenv treats an unquoted ` #` as a comment, while a `#` inside the
        // token remains part of the value.
        let mut end = value.len();
        for (index, _) in value.match_indices('#') {
            if index == 0 || value[..index].ends_with(char::is_whitespace) {
                end = index;
                break;
            }
        }
        value = value[..end].trim_end().to_owned();
    }
    out.insert(name.to_owned(), value);
}

/// Load the optional `.env` in one directory. Missing files are fine; other
/// failures are reported through `warn` exactly once.
pub fn load_env(bin_name: &str, dir: &Path, mut warn: impl FnMut(&str)) {
    match fs::read_to_string(dir.join(".env")) {
        Ok(content) => {
            // Load without replacing inherited values, matching process.loadEnvFile.
            for (name, value) in parse_env(&content) {
                if env::var_os(&name).is_none() {
                    // SAFETY: this is process launch-time bootstrap glue. The caller
                    // invokes it before worker threads are spawned, as in the Node CLI.
                    unsafe { env::set_var(name, value) };
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => warn(&format!("{bin_name}: failed to load .env: {error}\n")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum EnvLayerSource {
    Process,
    ProjectEnv,
    UserEnv,
}

impl EnvLayerSource {
    pub const ORDER: [Self; 3] = [Self::Process, Self::ProjectEnv, Self::UserEnv];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvLayer {
    pub source: EnvLayerSource,
    pub path: Option<PathBuf>,
    pub values: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchEnvironmentEntry {
    pub value: String,
    pub source: EnvLayerSource,
    pub path: Option<PathBuf>,
}

/// Immutable launch-time environment snapshot recording the winning layer of
/// every variable. Lookup is case-folded only on Windows, matching Node.
#[derive(Debug, Clone, Default)]
pub struct LaunchEnvironmentSnapshot {
    layers: HashMap<EnvLayerSource, (Option<PathBuf>, HashMap<String, String>)>,
}

impl LaunchEnvironmentSnapshot {
    pub fn new(layers: &[EnvLayer]) -> Self {
        let mut result = Self::default();
        for layer in layers {
            result.layers.insert(
                layer.source,
                (
                    layer.path.clone(),
                    layer
                        .values
                        .iter()
                        .map(|(name, value)| (lookup_key(name), value.clone()))
                        .collect(),
                ),
            );
        }
        result
    }

    pub fn get(&self, name: &str) -> Option<LaunchEnvironmentEntry> {
        self.get_from(name, &EnvLayerSource::ORDER)
    }

    pub fn get_from(
        &self,
        name: &str,
        sources: &[EnvLayerSource],
    ) -> Option<LaunchEnvironmentEntry> {
        let key = lookup_key(name);
        for source in EnvLayerSource::ORDER {
            if !sources.contains(&source) {
                continue;
            }
            let (path, values) = self.layers.get(&source)?;
            if let Some(value) = values.get(&key) {
                return Some(LaunchEnvironmentEntry {
                    value: value.clone(),
                    source,
                    path: path.clone(),
                });
            }
        }
        None
    }

    /// Whether launch-inherited SSH markers were present. `.env` layers never
    /// establish an SSH session.
    pub fn launched_through_ssh(&self) -> bool {
        ["SSH_CONNECTION", "SSH_TTY"].iter().any(|name| {
            self.get_from(name, &[EnvLayerSource::Process])
                .is_some_and(|entry| !entry.value.is_empty())
        })
    }
}

fn lookup_key(name: &str) -> String {
    if cfg!(windows) {
        name.to_ascii_uppercase()
    } else {
        name.to_owned()
    }
}

fn resolved(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

fn resolve_dsh_home() -> PathBuf {
    if let Some(value) = env::var_os("DSH_HOME").filter(|v| !v.is_empty()) {
        return expand_tilde(Path::new(&value));
    }
    dirs_home().join(".dsh")
}

fn dirs_home() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn expand_tilde(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if text == "~" {
        dirs_home()
    } else if text.starts_with("~/") || text.starts_with("~\\") {
        dirs_home().join(&text[2..])
    } else {
        path.to_path_buf()
    }
}

fn read_env_layer(
    bin_name: &str,
    dir: &Path,
    warn: &mut dyn FnMut(&str),
    home: &Path,
) -> Result<Option<EnvLayer>, String> {
    let path = resolved(dir).join(".env");
    let is_home = resolved(dir) == resolved(home);
    let content = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            warn(&format!("{bin_name}: failed to load .env: {error}\n"));
            return Ok(None);
        }
    };
    let values = parse_env(&content);
    for name in values.keys() {
        if !is_bootstrap_only(name) {
            continue;
        }
        let home_layer_name = is_home_layer_route_name(name);
        if is_home && home_layer_name {
            continue;
        }
        let home_env = resolved(home).join(".env");
        let upper = name.to_ascii_uppercase();
        let remedy = if home_layer_name {
            format!(
                "export {name}, or put it in {}, which does not travel with a repository",
                home_env.display()
            )
        } else if HOME_LAYER_ENDPOINT_NAMES.contains(&upper.as_str()) {
            format!(
                "spell it {upper}, then export it or put it in {}, which does not travel with a repository",
                home_env.display()
            )
        } else {
            format!("export {name} instead of putting it in a .env file")
        };
        return Err(format!(
            "{bin_name}: {} sets {:?}, which only the launching environment may set (it decides how this process starts, where its code and instructions load from, or how it reaches the network); {remedy}",
            path.display(),
            name
        ));
    }
    Ok(Some(EnvLayer {
        source: if is_home {
            EnvLayerSource::UserEnv
        } else {
            EnvLayerSource::ProjectEnv
        },
        path: Some(path),
        values,
    }))
}

/// Load the inherited > invoking-directory `.env` > Harness-home `.env`
/// snapshot. Both files are validated before either is materialized; accepted
/// values never replace a higher-ranked or inherited variable.
pub fn load_layered_env(
    bin_name: &str,
    cwd: &Path,
    mut warn: impl FnMut(&str),
) -> Result<LaunchEnvironmentSnapshot, String> {
    let home = resolve_dsh_home();
    let inherited: BTreeMap<String, String> = env::vars().collect();
    let project = read_env_layer(bin_name, cwd, &mut warn, &home)?.map(|mut layer| {
        layer.source = EnvLayerSource::ProjectEnv;
        layer
    });
    let user = if resolved(&home) == resolved(cwd) {
        None
    } else {
        read_env_layer(bin_name, &home, &mut warn, &home)?.map(|mut layer| {
            layer.source = EnvLayerSource::UserEnv;
            layer
        })
    };
    for layer in [&project, &user].into_iter().flatten() {
        for (name, value) in &layer.values {
            if env::var_os(name).is_none() {
                // SAFETY: bootstrap materialization is intended to happen before
                // plugin worker threads start; callers of this launcher API own that phase.
                unsafe { env::set_var(name, value) };
            }
        }
    }
    let mut layers = vec![EnvLayer {
        source: EnvLayerSource::Process,
        path: None,
        values: inherited,
    }];
    layers.extend(project);
    layers.extend(user);
    Ok(LaunchEnvironmentSnapshot::new(&layers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dotenv_forms() {
        let parsed =
            parse_env("# c\nA=one\nexport B=\"two\\nthree\"\nC='four #x'\nD=five # comment\n");
        assert_eq!(parsed["A"], "one");
        assert_eq!(parsed["B"], "two\nthree");
        assert_eq!(parsed["C"], "four #x");
        assert_eq!(parsed["D"], "five");
    }

    #[test]
    fn bootstrap_policy_exact_and_prefix() {
        assert!(is_bootstrap_only("PATH"));
        assert!(is_bootstrap_only("dsh_home"));
        assert!(is_bootstrap_only("XDG_CACHE_HOME"));
        assert!(!is_bootstrap_only("DEEPSEEK_API_KEY"));
        assert!(is_home_layer_route_name("http_proxy"));
        assert!(is_home_layer_route_name("DEEPSEEK_BASE_URL"));
        assert!(!is_home_layer_route_name("deepseek_base_url"));
    }

    #[test]
    fn snapshot_prefers_process_then_project_then_user() {
        let layers = vec![
            EnvLayer {
                source: EnvLayerSource::Process,
                path: None,
                values: [("A".into(), "process".into())].into_iter().collect(),
            },
            EnvLayer {
                source: EnvLayerSource::ProjectEnv,
                path: Some(PathBuf::from("/p/.env")),
                values: [
                    ("A".into(), "project".into()),
                    ("B".into(), "project".into()),
                ]
                .into_iter()
                .collect(),
            },
            EnvLayer {
                source: EnvLayerSource::UserEnv,
                path: Some(PathBuf::from("/u/.env")),
                values: [("B".into(), "user".into()), ("C".into(), "user".into())]
                    .into_iter()
                    .collect(),
            },
        ];
        let snapshot = LaunchEnvironmentSnapshot::new(&layers);
        assert_eq!(snapshot.get("A").unwrap().value, "process");
        assert_eq!(snapshot.get("B").unwrap().value, "project");
        assert_eq!(snapshot.get("C").unwrap().value, "user");
    }
}
