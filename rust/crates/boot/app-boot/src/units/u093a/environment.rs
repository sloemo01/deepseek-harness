use dsh_prelude::anyhow::{Result, bail};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvironmentLayer {
    Home,
    Project,
    Inherited,
}

pub struct LaunchEnvironment(BTreeMap<String, (String, String, EnvironmentLayer)>);

impl LaunchEnvironment {
    pub fn source(&self, key: &str) -> Option<EnvironmentLayer> {
        self.0.get(&platform_key(key)).map(|(_, _, layer)| *layer)
    }

    pub fn values(&self) -> BTreeMap<String, String> {
        self.0
            .values()
            .map(|(key, value, _)| (key.clone(), value.clone()))
            .collect()
    }
}

fn platform_key(key: &str) -> String {
    if cfg!(windows) {
        key.to_ascii_uppercase()
    } else {
        key.to_owned()
    }
}

const BOOTSTRAP: &[&str] = &[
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
const PREFIXES: &[&str] = &["DSH_", "XDG_", "DYLD_", "BASH_FUNC_"];
const PROXIES: &[&str] = &["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"];
const ENDPOINTS: &[&str] = &["DEEPSEEK_BASE_URL", "DEEPSEEK_SEARCH_BASE_URL"];

fn parse(input: &str) -> BTreeMap<String, String> {
    let mut entries = BTreeMap::new();
    let mut rest = input.trim_start_matches('\u{feff}');
    while !rest.is_empty() {
        let (line, remainder) = rest.split_once('\n').unwrap_or((rest, ""));
        rest = remainder;
        let line = line.trim_start();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty()
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
        {
            continue;
        }
        let value = value.trim_start();
        let parsed = match value.as_bytes().first() {
            Some(&quote @ (b'\'' | b'"' | b'`')) => {
                let quote = char::from(quote);
                let quoted = &value[1..];
                if let Some((text, _)) = quoted.split_once(quote) {
                    if quote == '"' {
                        text.replace("\\n", "\n")
                    } else {
                        text.to_owned()
                    }
                } else if let Some((text, trailing)) = rest.split_once(quote) {
                    rest = trailing
                        .split_once('\n')
                        .map_or("", |(_, remainder)| remainder);
                    let text = format!("{}\n{text}", quoted.trim_end_matches('\r'));
                    if quote == '"' {
                        text.replace("\\n", "\n")
                    } else {
                        text
                    }
                } else {
                    value.split('#').next().unwrap_or("").trim_end().to_owned()
                }
            }
            _ => value.split('#').next().unwrap_or("").trim_end().to_owned(),
        };
        entries.insert(key.to_owned(), parsed);
    }
    entries
}

fn read_layer(
    path: &Path,
    home_file: &Path,
    warn: &mut impl FnMut(String),
) -> Result<BTreeMap<String, String>> {
    let content = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                warn(format!(
                    "dsh: failed to load .env {}: {error}",
                    path.display()
                ));
            }
            return Ok(BTreeMap::new());
        }
    };
    let values = parse(&String::from_utf8_lossy(&content));
    for key in values.keys() {
        let upper = key.to_ascii_uppercase();
        if !BOOTSTRAP.contains(&upper.as_str())
            && !PREFIXES.iter().any(|prefix| upper.starts_with(prefix))
        {
            continue;
        }
        let route_name = PROXIES.contains(&upper.as_str()) || ENDPOINTS.contains(&key.as_str());
        if route_name && path == home_file {
            continue;
        }
        let remedy = if route_name {
            format!(
                "export {key}, or put it in {}, which does not travel with a repository",
                home_file.display()
            )
        } else if ENDPOINTS.contains(&upper.as_str()) {
            format!(
                "spell it {upper}, then export it or put it in {}, which does not travel with a repository",
                home_file.display()
            )
        } else {
            format!("export {key} instead of putting it in a .env file")
        };
        bail!(
            "dsh: {} sets {key:?}, which only the launching environment may set (it decides how this process starts, where its code and instructions load from, or how it reaches the network); {remedy}",
            path.display()
        );
    }
    Ok(values)
}

/// Validate both files before constructing a snapshot. Process-global variables
/// stay untouched so parallel profile starts can use distinct maps.
pub fn environment(
    cwd: &Path,
    home: &Path,
    inherited: impl IntoIterator<Item = (String, String)>,
    mut warn: impl FnMut(String),
) -> Result<LaunchEnvironment> {
    let home_file: PathBuf = std::path::absolute(home)?.join(".env");
    let project_file = std::path::absolute(cwd)?.join(".env");
    let home_values = read_layer(&home_file, &home_file, &mut warn)?;
    let project_values = if project_file == home_file {
        BTreeMap::new()
    } else {
        read_layer(&project_file, &home_file, &mut warn)?
    };
    let mut entries = BTreeMap::new();
    for (values, layer) in [
        (home_values, EnvironmentLayer::Home),
        (project_values, EnvironmentLayer::Project),
    ] {
        entries.extend(
            values
                .into_iter()
                .map(|(name, value)| (platform_key(&name), (name, value, layer))),
        );
    }
    entries.extend(inherited.into_iter().map(|(name, value)| {
        (
            platform_key(&name),
            (name, value, EnvironmentLayer::Inherited),
        )
    }));
    Ok(LaunchEnvironment(entries))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing_keeps_quoted_comments_and_multiline_values() {
        let parsed =
            parse("export KEY = \"line1\\nline2\" # remark\nNAME='a\nb#c'\nRAW= value # comment\n");
        assert_eq!(parsed["KEY"], "line1\nline2");
        assert_eq!(parsed["NAME"], "a\nb#c");
        assert_eq!(parsed["RAW"], "value");
    }
}
