//! Linux file associations from GIO, with shared XDG metadata and artwork lookup.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use dsh_prelude::tokio::fs;

use super::desktop_entry::{
    desktop_application_icon, desktop_data_directories, desktop_entry_fields,
};
use super::runner::{
    NativeCommandError, NativeCommandRunner, NativeCommandSignal, WindowVisibility,
};
use super::types::{NativeFileApplication, ProcessEnv, base64_encode};

fn relative_desktop_id(root: &str, path: &str) -> String {
    let root = Path::new(root);
    let path = Path::new(path);
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("-")
}

/// Find a desktop id, including ids derived from nested application directories.
fn desktop_file(
    root: String,
    id: String,
    directory: String,
) -> Pin<Box<dyn Future<Output = Option<String>> + Send>> {
    Box::pin(async move {
        let mut read_dir = match fs::read_dir(&directory).await {
            Ok(read_dir) => read_dir,
            Err(_) => return None,
        };
        let mut entries = Vec::new();
        loop {
            match read_dir.next_entry().await {
                Ok(Some(entry)) => entries.push(entry),
                Ok(None) => break,
                Err(_) => return None,
            }
        }
        for entry in &entries {
            let path = entry.path();
            let is_directory = entry
                .file_type()
                .await
                .map(|kind| kind.is_dir())
                .unwrap_or(false);
            if !is_directory && relative_desktop_id(&root, &path.display().to_string()) == id {
                return Some(path.display().to_string());
            }
        }
        for entry in entries {
            if entry
                .file_type()
                .await
                .map(|kind| kind.is_dir())
                .unwrap_or(false)
            {
                let nested = entry.path().display().to_string();
                if let Some(found) = desktop_file(root.clone(), id.clone(), nested).await {
                    return Some(found);
                }
            }
        }
        None
    })
}

fn parse_content_type(stdout: &str) -> Option<String> {
    let position = stdout.find("standard::content-type:")?;
    let rest = &stdout[position + "standard::content-type:".len()..];
    let rest = rest.trim_start();
    let end = rest
        .find(|character: char| character.is_whitespace())
        .unwrap_or(rest.len());
    (end > 0).then(|| rest[..end].to_string())
}

fn parse_preferred(stdout: &str) -> Option<String> {
    for line in stdout.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !line.starts_with("Default application") {
            continue;
        }
        let colon = line.rfind(':')?;
        let value = line[colon + 1..].trim();
        if value.ends_with(".desktop") && !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

fn parse_desktop_ids(stdout: &str, preferred: Option<&str>) -> Vec<String> {
    let mut ids = Vec::<String>::new();
    if let Some(preferred) = preferred {
        ids.push(preferred.to_string());
    }
    for line in stdout.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.chars().next().is_some_and(char::is_whitespace) {
            let id = line.trim();
            if id.ends_with(".desktop") && !ids.iter().any(|seen| seen == id) {
                ids.push(id.to_string());
            }
        }
    }
    ids
}

fn locale_without_encoding(locale: &str) -> String {
    locale.split('.').next().unwrap_or("").to_string()
}

fn language_part(locale: &str) -> String {
    locale.split('_').next().unwrap_or("").to_string()
}

fn home_directory() -> String {
    std::env::var("HOME").unwrap_or_else(|_| "/".to_string())
}

/// Query all registered file handlers from GIO without executing desktop-entry
/// command text. The desktop's current default is marked.
pub async fn linux_file_applications(
    path: &str,
    signal: &NativeCommandSignal,
    run: &dyn NativeCommandRunner,
    env: &ProcessEnv,
) -> Result<Vec<NativeFileApplication>, NativeCommandError> {
    let info = run
        .run(
            "gio",
            &[
                "info".to_string(),
                "-a".to_string(),
                "standard::content-type".to_string(),
                path.to_string(),
            ],
            signal,
            WindowVisibility::Hidden,
        )
        .await?;
    let Some(mime) = parse_content_type(&info.stdout) else {
        return Err(NativeCommandError::invalid(
            "GIO did not identify the file content type",
        ));
    };
    let result = run
        .run(
            "env",
            &[
                "LC_ALL=C".to_string(),
                "gio".to_string(),
                "mime".to_string(),
                mime,
            ],
            signal,
            WindowVisibility::Hidden,
        )
        .await?;
    let preferred = parse_preferred(&result.stdout);
    let ids = parse_desktop_ids(&result.stdout, preferred.as_deref());
    let home = env.get("HOME").cloned().unwrap_or_else(home_directory);
    let directories = desktop_data_directories(&home, env);
    let locale = locale_without_encoding(
        env.get("LC_ALL")
            .or_else(|| env.get("LC_MESSAGES"))
            .or_else(|| env.get("LANG"))
            .map(String::as_str)
            .unwrap_or(""),
    );
    let language = language_part(&locale);
    let mut applications = Vec::new();
    for id in ids {
        signal.throw_if_aborted()?;
        let mut entry_path = None;
        for directory in &directories {
            let root = PathBuf::from(directory).join("applications");
            entry_path = desktop_file(
                root.display().to_string(),
                id.clone(),
                root.display().to_string(),
            )
            .await;
            if entry_path.is_some() {
                break;
            }
        }
        let Some(entry_path) = entry_path else {
            continue;
        };
        let text = fs::read_to_string(&entry_path).await.map_err(|error| {
            NativeCommandError::invalid(format!(
                "failed to read desktop entry {entry_path}: {error}"
            ))
        })?;
        let fields = desktop_entry_fields(&text);
        let localized = format!("Name[{locale}]");
        let language_key = format!("Name[{language}]");
        let name = fields
            .get(&localized)
            .or_else(|| fields.get(&language_key))
            .or_else(|| fields.get("Name"));
        let Some(name) = name else {
            continue;
        };
        if fields.get("Hidden").is_some_and(|hidden| hidden == "true") {
            continue;
        }
        let icon = match fields.get("Icon") {
            Some(icon_name) => desktop_application_icon(icon_name, &directories).await,
            None => None,
        };
        applications.push(NativeFileApplication {
            id: entry_path,
            name: name.clone(),
            default: preferred.as_ref().is_some_and(|preferred| *preferred == id),
            icon: icon.map(|icon| {
                format!(
                    "data:{};base64,{}",
                    icon.content_type,
                    base64_encode(&icon.bytes)
                )
            }),
        });
    }
    Ok(applications)
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use dsh_prelude::async_trait;

    use super::*;
    use crate::units::u082c::file_applications::{
        native_file_applications, open_native_file_application,
    };
    use crate::units::u082c::path_opener::PathOpenerInternals;
    use crate::units::u082c::runner::CommandOutput;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn block_on_test(future: impl Future<Output = ()>) {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future);
    }

    struct GioRunner {
        calls: Mutex<Vec<(String, Vec<String>)>>,
    }

    #[async_trait]
    impl NativeCommandRunner for GioRunner {
        async fn run(
            &self,
            command: &str,
            args: &[String],
            _signal: &NativeCommandSignal,
            window: WindowVisibility,
        ) -> Result<CommandOutput, NativeCommandError> {
            assert_eq!(window, WindowVisibility::Hidden);
            self.calls
                .lock()
                .unwrap()
                .push((command.to_string(), args.to_vec()));
            let stdout = if command == "gio" && args.first().is_some_and(|arg| arg == "info") {
                "  standard::content-type: audio/mpeg\n"
            } else if command == "env" {
                "Default application for audio/mpeg: player.desktop\nRegistered applications:\n  player.desktop\n  nested-other.desktop\n  missing.desktop\nRecommended applications:\n  player.desktop\n"
            } else {
                ""
            };
            Ok(CommandOutput {
                stdout: stdout.to_string(),
                stderr: String::new(),
            })
        }
    }

    #[test]
    fn resolves_gio_handlers_desktop_names_and_artwork() {
        block_on_test(async {
            let unique = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "dsh-native-command-linux-test-{}-{unique}",
                std::process::id()
            ));
            let applications = root.join("applications");
            std::fs::create_dir_all(applications.join("nested")).unwrap();
            std::fs::create_dir_all(root.join("pixmaps")).unwrap();
            std::fs::write(
                applications.join("player.desktop"),
                "[Desktop Entry]\nName=Player\nName[zh_CN]=播放器\nIcon=player\nExec=player %f\n[Desktop Action Extra]\nName=Wrong\n",
            )
            .unwrap();
            std::fs::write(
                applications.join("nested").join("other.desktop"),
                "[Desktop Entry]\nName=Other\nExec=other %f\n",
            )
            .unwrap();
            std::fs::write(
                root.join("pixmaps").join("player.svg"),
                "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            )
            .unwrap();
            let runner = Arc::new(GioRunner {
                calls: Mutex::new(Vec::new()),
            });
            let env = [
                ("XDG_DATA_HOME".to_string(), root.display().to_string()),
                ("XDG_DATA_DIRS".to_string(), String::new()),
                ("LANG".to_string(), "zh_CN.UTF-8".to_string()),
            ]
            .into_iter()
            .collect();
            let internals = PathOpenerInternals {
                platform: Some("linux".to_string()),
                os_release: Some("linux".to_string()),
                env: Some(env),
                run: Some(runner.clone()),
            };
            let signal = NativeCommandSignal::new();
            let apps = native_file_applications("/file.mp3", &signal, &internals)
                .await
                .unwrap();
            assert_eq!(apps.len(), 2);
            assert_eq!(apps[0].name, "播放器");
            assert!(apps[0].default);
            assert_eq!(
                apps[0].id,
                applications.join("player.desktop").display().to_string()
            );
            assert!(
                apps[0]
                    .icon
                    .as_deref()
                    .is_some_and(|icon| icon.starts_with("data:image/svg+xml;base64,"))
            );
            assert_eq!(apps[1].name, "Other");
            assert!(!apps[1].default);
            assert_eq!(apps[1].icon, None);
            open_native_file_application("/file.mp3", &apps[0].id, &signal, &internals)
                .await
                .unwrap();
            let calls = runner.calls.lock().unwrap();
            assert_eq!(
                calls.last(),
                Some(&(
                    "gio".to_string(),
                    vec![
                        "launch".to_string(),
                        apps[0].id.clone(),
                        "/file.mp3".to_string()
                    ]
                ))
            );
            drop(calls);
            let _ = std::fs::remove_dir_all(root);
        });
    }

    #[test]
    fn parses_gio_output() {
        let output = "Default application for audio/mpeg: player.desktop\nRegistered applications:\n  player.desktop\n  nested-other.desktop\n";
        let preferred = parse_preferred(output);
        assert_eq!(preferred.as_deref(), Some("player.desktop"));
        assert_eq!(
            parse_desktop_ids(output, preferred.as_deref()),
            vec!["player.desktop", "nested-other.desktop"]
        );
    }

    #[test]
    fn parses_content_type() {
        assert_eq!(
            parse_content_type("  standard::content-type: audio/mpeg\n"),
            Some("audio/mpeg".to_string())
        );
    }
}
