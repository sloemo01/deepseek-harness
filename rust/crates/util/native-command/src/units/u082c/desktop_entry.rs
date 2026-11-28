//! Shared XDG desktop-entry fields and icon lookup for application catalogs.

use std::collections::BTreeMap;
use std::path::Path;

use dsh_prelude::tokio::fs;

use super::types::ProcessEnv;

/// Decoded application icon bytes suitable for an image response or data URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopIcon {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}

/// Read the main desktop-entry section without interpreting executable commands.
/// Action sections are excluded.
pub fn desktop_entry_fields(text: &str) -> BTreeMap<String, String> {
    let mut main = false;
    let mut fields = BTreeMap::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            main = trimmed == "[Desktop Entry]";
            continue;
        }
        if !main || trimmed.starts_with('#') {
            continue;
        }
        if let Some(separator) = trimmed.find('=') {
            if separator > 0 {
                fields.insert(
                    trimmed[..separator].trim().to_string(),
                    trimmed[separator + 1..].trim().to_string(),
                );
            }
        }
    }
    fields
}

fn env_value<'a>(env: &'a ProcessEnv, name: &str) -> Option<&'a str> {
    env.get(name).map(String::as_str)
}

/// Resolve XDG application and icon roots in desktop precedence order:
/// data-home followed by system data directories.
pub fn desktop_data_directories(home: &str, env: &ProcessEnv) -> Vec<String> {
    let data_home = env_value(env, "XDG_DATA_HOME")
        .map(str::to_string)
        .unwrap_or_else(|| {
            Path::new(home)
                .join(".local")
                .join("share")
                .display()
                .to_string()
        });
    let mut directories = vec![data_home];
    let data_dirs = env_value(env, "XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share");
    directories.extend(
        data_dirs
            .split(':')
            .filter(|directory| !directory.is_empty())
            .map(str::to_string),
    );
    directories
}

/// Read an installed PNG or SVG icon; absent paths and directories have no pixels.
async fn read_icon(path: &str) -> Option<DesktopIcon> {
    let content_type = if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else {
        return None;
    };
    let metadata = fs::metadata(path).await.ok()?;
    if !metadata.is_file() {
        return None;
    }
    let bytes = fs::read(path).await.ok()?;
    Some(DesktopIcon {
        bytes,
        content_type,
    })
}

/// Resolve an absolute icon path or an installed hicolor/pixmaps icon name.
pub async fn desktop_application_icon(name: &str, directories: &[String]) -> Option<DesktopIcon> {
    if Path::new(name).is_absolute() {
        return read_icon(name).await;
    }
    for directory in directories {
        for size in ["512x512", "256x256", "128x128", "64x64", "48x48", "32x32"] {
            for extension in ["png", "svg"] {
                let path = Path::new(directory)
                    .join("icons")
                    .join("hicolor")
                    .join(size)
                    .join("apps")
                    .join(format!("{name}.{extension}"));
                if let Some(icon) = read_icon(&path.display().to_string()).await {
                    return Some(icon);
                }
            }
        }
        let scalable = Path::new(directory)
            .join("icons")
            .join("hicolor")
            .join("scalable")
            .join("apps")
            .join(format!("{name}.svg"));
        if let Some(icon) = read_icon(&scalable.display().to_string()).await {
            return Some(icon);
        }
        for extension in ["png", "svg"] {
            let path = Path::new(directory)
                .join("pixmaps")
                .join(format!("{name}.{extension}"));
            if let Some(icon) = read_icon(&path.display().to_string()).await {
                return Some(icon);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_main_entry_fields() {
        let fields = desktop_entry_fields(
            "[Desktop Entry]\nName=Player\nExec=player %f\n[Desktop Action X]\nName=Wrong\n",
        );
        assert_eq!(fields.get("Name"), Some(&"Player".to_string()));
        assert_eq!(fields.get("Exec"), Some(&"player %f".to_string()));
    }

    #[test]
    fn orders_xdg_roots() {
        let env = [
            (
                "XDG_DATA_HOME".to_string(),
                "/home/x/.local/share".to_string(),
            ),
            ("XDG_DATA_DIRS".to_string(), "/a:/b".to_string()),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            desktop_data_directories("/home/x", &env),
            vec!["/home/x/.local/share", "/a", "/b"]
        );
    }
}
