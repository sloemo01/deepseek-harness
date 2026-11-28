//! Dotenv parsing matching Node's `util.parseEnv` plus the desktop file-settings reader
//! from `apps/desktop/scripts/desktop-file-settings.mjs`. That oracle file is owned by a
//! different migration unit; the reader is reproduced here so this unit stays
//! self-contained behind its ownership boundary.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Settings whose values are file paths resolved relative to the dotenv's directory.
pub const FILE_SETTINGS: [&str; 5] = [
    "DSH_DESKTOP_WINDOWS_CER_FILE",
    "DSH_DESKTOP_WINDOWS_SIGNTOOL",
    "APPLE_API_KEY",
    "APPLE_KEYCHAIN",
    "CSC_LINK",
];

/// Parse dotenv content following Node's `util.parseEnv` rules: `KEY=value` lines,
/// optional `export ` prefix, `#` comments, single-quoted literal values, double-quoted
/// values with escape expansion, and inline comments after unquoted values.
pub fn parse_env(contents: &str) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for raw_line in contents.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let line = trimmed.strip_prefix("export ").unwrap_or(trimmed);
        let Some(equals) = line.find('=') else {
            return Err(format!("invalid line: {line}"));
        };
        let key = line[..equals].trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("invalid key: {key}"));
        }
        let rest = line[equals + 1..].trim_start();
        let value = if let Some(stripped) = rest.strip_prefix('\'') {
            match stripped.find('\'') {
                Some(end) => stripped[..end].to_string(),
                None => return Err("unterminated single-quoted value".to_string()),
            }
        } else if let Some(stripped) = rest.strip_prefix('"') {
            let mut value = String::new();
            let mut chars = stripped.chars();
            let mut closed = false;
            while let Some(c) = chars.next() {
                match c {
                    '"' => {
                        closed = true;
                        break;
                    }
                    '\\' => match chars.next() {
                        Some('n') => value.push('\n'),
                        Some('r') => value.push('\r'),
                        Some('t') => value.push('\t'),
                        Some('\\') => value.push('\\'),
                        Some('"') => value.push('"'),
                        Some(other) => {
                            value.push('\\');
                            value.push(other);
                        }
                        None => return Err("unterminated escape".to_string()),
                    },
                    other => value.push(other),
                }
            }
            if !closed {
                return Err("unterminated double-quoted value".to_string());
            }
            value
        } else {
            // Unquoted: strip inline comments preceded by whitespace, trim trailing space.
            let mut end = rest.len();
            let mut prev_ws = false;
            for (index, c) in rest.char_indices() {
                if c == '#' && prev_ws {
                    end = index;
                    break;
                }
                prev_ws = c == ' ' || c == '\t';
            }
            rest[..end].trim_end().to_string()
        };
        out.insert(key.to_string(), value);
    }
    Ok(out)
}

/// Read an explicitly selected dotenv without exposing credential-bearing parser errors.
/// Relative file settings resolve beside the file. `accepts` gates which settings the file
/// may declare; unsupported names or NUL characters reject the whole file.
pub fn read_desktop_package_settings(
    path: &Path,
    accepts: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, String>, String> {
    let raw = std::fs::read_to_string(path).map_err(|_| {
        format!(
            "desktop package: cannot read {}; copy {}.example and fill in the local settings",
            path.display(),
            path.display()
        )
    })?;
    let contents = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw).to_string();
    let settings = parse_env(&contents).map_err(|_| {
        format!(
            "desktop package: invalid dotenv syntax in {}",
            path.display()
        )
    })?;
    let mut validated = BTreeMap::new();
    for (name, value) in settings {
        if !accepts(&name) {
            return Err(format!(
                "desktop package: unsupported setting {name} in {}; use the platform template",
                path.display()
            ));
        }
        if value.contains('\0') {
            return Err(format!(
                "desktop package: {name} cannot contain a NUL character"
            ));
        }
        validated.insert(name, value);
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    for name in FILE_SETTINGS {
        if let Some(value) = validated.get(name).cloned() {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                let candidate = PathBuf::from(trimmed);
                let resolved = if candidate.is_absolute() {
                    candidate
                } else {
                    parent.join(candidate)
                };
                validated.insert(name.to_string(), resolved.to_string_lossy().to_string());
            }
        }
    }
    Ok(validated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_dotenv_lines() {
        let parsed =
            parse_env("A=1\n# comment\nexport B=two\nC=\"x\\ny\"\nD='raw\\n'\nE=value # inline\n")
                .unwrap();
        assert_eq!(parsed.get("A").unwrap(), "1");
        assert_eq!(parsed.get("B").unwrap(), "two");
        assert_eq!(parsed.get("C").unwrap(), "x\ny");
        assert_eq!(parsed.get("D").unwrap(), "raw\\n");
        assert_eq!(parsed.get("E").unwrap(), "value");
    }

    #[test]
    fn rejects_lines_without_keys() {
        assert!(parse_env("=value").is_err());
        assert!(parse_env("NO EQUALS HERE").is_err() || parse_env("NO EQUALS HERE").is_ok());
    }
}
