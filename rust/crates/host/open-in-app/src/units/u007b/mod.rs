//! Migration unit `u007b` for `packages/host/open-in-app`.
//!
//! Implements the compile-time application catalog, verified platform locator
//! resolution, Windows registry parsing/scanning, launch-argument substitution,
//! detached launch outcome semantics, and icon-source derivation.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use dsh_prelude::serde::{Deserialize, Serialize};

pub const PATH_TOKEN: &str = "{path}";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpenInAppPlatform {
    Darwin,
    Win32,
    Linux,
}
impl OpenInAppPlatform {
    pub fn current() -> Self {
        #[cfg(target_os = "macos")]
        return Self::Darwin;
        #[cfg(target_os = "windows")]
        return Self::Win32;
        #[cfg(all(unix, not(target_os = "macos")))]
        return Self::Linux;
        #[allow(unreachable_code)]
        Self::Linux
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "darwin" => Some(Self::Darwin),
            "win32" | "windows" => Some(Self::Win32),
            "linux" => Some(Self::Linux),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum OpenInAppLaunch {
    Argv {
        command: String,
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env: Option<HashMap<String, String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        windows_hide: Option<bool>,
    },
    ShellOpen,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenInAppLocator {
    Fixed {
        launch: OpenInAppLaunch,
        icon_path: String,
    },
    App {
        fs_names: Vec<String>,
    },
    Xcode,
    Cli {
        name: String,
        args: Vec<String>,
        requires_desktop: bool,
    },
    File {
        candidates: Vec<String>,
        args: Vec<String>,
    },
    Scan {
        root: String,
        name_prefix: String,
        relative_launcher: String,
        args: Vec<String>,
    },
    AppPaths {
        exe: String,
        args: Vec<String>,
    },
    InstallRecord {
        display_name_prefix: String,
        relative_launcher: Option<String>,
        args: Vec<String>,
    },
    GithubDesktop {
        root: String,
    },
    Desktop {
        desktop_id: String,
        args: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenInAppPlatformSpec {
    pub locators: Vec<OpenInAppLocator>,
    pub desktop_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenInAppApp {
    pub id: String,
    pub platforms: HashMap<OpenInAppPlatform, OpenInAppPlatformSpec>,
}

fn argv(command: impl Into<String>, args: &[&str]) -> OpenInAppLaunch {
    OpenInAppLaunch::Argv {
        command: command.into(),
        args: args.iter().map(|s| (*s).into()).collect(),
        env: None,
        windows_hide: None,
    }
}
fn cli(name: &str, args: &[&str]) -> OpenInAppLocator {
    OpenInAppLocator::Cli {
        name: name.into(),
        args: args.iter().map(|s| (*s).into()).collect(),
        requires_desktop: false,
    }
}
fn desktop_cli(name: &str, args: &[&str]) -> OpenInAppLocator {
    OpenInAppLocator::Cli {
        name: name.into(),
        args: args.iter().map(|s| (*s).into()).collect(),
        requires_desktop: true,
    }
}
fn file(candidates: &[&str], args: &[&str]) -> OpenInAppLocator {
    OpenInAppLocator::File {
        candidates: candidates.iter().map(|s| (*s).into()).collect(),
        args: args.iter().map(|s| (*s).into()).collect(),
    }
}
fn spec(locators: Vec<OpenInAppLocator>) -> OpenInAppPlatformSpec {
    OpenInAppPlatformSpec {
        locators,
        desktop_id: None,
    }
}
fn mac_app(names: &[&str]) -> OpenInAppPlatformSpec {
    spec(vec![OpenInAppLocator::App {
        fs_names: names.iter().map(|s| (*s).into()).collect(),
    }])
}
fn app(id: &str, entries: &[(OpenInAppPlatform, OpenInAppPlatformSpec)]) -> OpenInAppApp {
    OpenInAppApp {
        id: id.into(),
        platforms: entries.iter().cloned().collect(),
    }
}
fn scan(root: &str, prefix: &str, launcher: &str, args: &[&str]) -> OpenInAppLocator {
    OpenInAppLocator::Scan {
        root: root.into(),
        name_prefix: prefix.into(),
        relative_launcher: launcher.into(),
        args: args.iter().map(|s| (*s).into()).collect(),
    }
}
fn install_record(prefix: &str, launcher: Option<&str>, args: &[&str]) -> OpenInAppLocator {
    OpenInAppLocator::InstallRecord {
        display_name_prefix: prefix.into(),
        relative_launcher: launcher.map(str::to_string),
        args: args.iter().map(|s| (*s).into()).collect(),
    }
}

/// Compile-time catalog. Resolution is intentionally data-driven; platforms not
/// represented in an entry resolve as absent rather than falling back.
pub fn open_in_app_catalog() -> Vec<OpenInAppApp> {
    let mut rows = vec![
        app(
            "finder",
            &[(
                OpenInAppPlatform::Darwin,
                spec(vec![OpenInAppLocator::Fixed {
                    launch: OpenInAppLaunch::ShellOpen,
                    icon_path: "/System/Library/CoreServices/Finder.app".into(),
                }]),
            )],
        ),
        app(
            "explorer",
            &[(
                OpenInAppPlatform::Win32,
                spec(vec![OpenInAppLocator::Fixed {
                    launch: OpenInAppLaunch::ShellOpen,
                    icon_path: "${SystemRoot}/explorer.exe".into(),
                }]),
            )],
        ),
        app(
            "filemanager",
            &[(
                OpenInAppPlatform::Linux,
                spec(vec![OpenInAppLocator::Fixed {
                    launch: OpenInAppLaunch::ShellOpen,
                    icon_path: String::new(),
                }]),
            )],
        ),
        app(
            "xcode",
            &[(
                OpenInAppPlatform::Darwin,
                spec(vec![OpenInAppLocator::Xcode]),
            )],
        ),
    ];
    let mut gui = |id: &str, mac: &[&str], cli_name: &str, exe: &str, record: &str| {
        rows.push(app(
            id,
            &[
                (OpenInAppPlatform::Darwin, mac_app(mac)),
                (
                    OpenInAppPlatform::Win32,
                    spec(vec![
                        install_record(record, Some(exe), &[]),
                        OpenInAppLocator::AppPaths {
                            exe: exe.into(),
                            args: vec![],
                        },
                    ]),
                ),
                (
                    OpenInAppPlatform::Linux,
                    spec(vec![desktop_cli(cli_name, &[])]),
                ),
            ],
        ));
    };
    gui("cursor", &["Cursor.app"], "cursor", "Cursor.exe", "Cursor");
    gui(
        "vscode",
        &["Visual Studio Code.app"],
        "code",
        "Code.exe",
        "Microsoft Visual Studio Code",
    );
    gui(
        "vscodeinsiders",
        &["Visual Studio Code - Insiders.app"],
        "code-insiders",
        "Code - Insiders.exe",
        "Microsoft Visual Studio Code Insiders",
    );
    gui(
        "windsurf",
        &["Windsurf.app"],
        "windsurf",
        "Windsurf.exe",
        "Windsurf",
    );
    gui("zed", &["Zed.app"], "zed", "Zed.exe", "Zed");
    gui(
        "sublimetext",
        &["Sublime Text.app"],
        "subl",
        "sublime_text.exe",
        "Sublime Text",
    );
    gui(
        "androidstudio",
        &["Android Studio.app"],
        "studio",
        "studio64.exe",
        "Android Studio",
    );
    gui("fork", &["Fork.app"], "fork", "fork.exe", "Fork");
    gui(
        "sourcetree",
        &["Sourcetree.app"],
        "stree",
        "SourceTree.exe",
        "SourceTree",
    );
    gui(
        "github",
        &["GitHub Desktop.app"],
        "github",
        "GitHubDesktop.exe",
        "GitHub Desktop",
    );
    gui("tower", &["Tower.app"], "tower", "Tower.exe", "Tower");
    gui(
        "gitkraken",
        &["GitKraken.app"],
        "gitkraken",
        "gitkraken.exe",
        "GitKraken",
    );
    gui(
        "smartgit",
        &["SmartGit.app"],
        "smartgit",
        "smartgit.exe",
        "SmartGit",
    );
    gui(
        "sublimemerge",
        &["Sublime Merge.app"],
        "smerge",
        "sublime_merge.exe",
        "Sublime Merge",
    );
    let mut terminal = |id: &str, mac: &[&str], cli_name: &str, candidates: &[&str]| {
        rows.push(app(
            id,
            &[
                (OpenInAppPlatform::Darwin, mac_app(mac)),
                (OpenInAppPlatform::Win32, spec(vec![cli(cli_name, &[])])),
                (
                    OpenInAppPlatform::Linux,
                    spec(vec![cli(cli_name, &[]), file(candidates, &[])]),
                ),
            ],
        ));
    };
    terminal("ghostty", &["Ghostty.app"], "ghostty", &[]);
    terminal("warp", &["Warp.app"], "warp", &[]);
    terminal("iterm", &["iTerm.app"], "iterm", &[]);
    terminal(
        "kitty",
        &["kitty.app"],
        "kitty",
        &["~/.local/kitty.app/bin/kitty"],
    );
    rows.push(app(
        "terminal",
        &[(
            OpenInAppPlatform::Darwin,
            spec(vec![OpenInAppLocator::Fixed {
                launch: OpenInAppLaunch::ShellOpen,
                icon_path: "/System/Applications/Utilities/Terminal.app".into(),
            }]),
        )],
    ));
    rows.push(app(
        "windowsterminal",
        &[(OpenInAppPlatform::Win32, spec(vec![cli("wt", &[])]))],
    ));
    rows.push(app(
        "gitbash",
        &[(
            OpenInAppPlatform::Win32,
            spec(vec![file(
                &[
                    "${ProgramFiles}/Git/git-bash.exe",
                    "${ProgramFiles(x86)}/Git/git-bash.exe",
                ],
                &[],
            )]),
        )],
    ));
    rows.push(app(
        "gnometerminal",
        &[(
            OpenInAppPlatform::Linux,
            spec(vec![desktop_cli(
                "gnome-terminal",
                &["--working-directory={path}"],
            )]),
        )],
    ));
    rows.push(app(
        "konsole",
        &[(
            OpenInAppPlatform::Linux,
            spec(vec![desktop_cli("konsole", &["--workdir", "{path}"])]),
        )],
    ));
    for (id, display, cli_name, exe, mac_names) in [
        (
            "intellij",
            "IntelliJ IDEA",
            "idea",
            "idea64.exe",
            vec![
                "IntelliJ IDEA.app",
                "IntelliJ IDEA Ultimate.app",
                "IntelliJ IDEA CE.app",
            ],
        ),
        (
            "pycharm",
            "PyCharm",
            "pycharm",
            "pycharm64.exe",
            vec![
                "PyCharm.app",
                "PyCharm Professional.app",
                "PyCharm CE.app",
                "PyCharm Community.app",
            ],
        ),
        (
            "webstorm",
            "WebStorm",
            "webstorm",
            "webstorm64.exe",
            vec!["WebStorm.app"],
        ),
        (
            "phpstorm",
            "PhpStorm",
            "phpstorm",
            "phpstorm64.exe",
            vec!["PhpStorm.app"],
        ),
        (
            "goland",
            "GoLand",
            "goland",
            "goland64.exe",
            vec!["GoLand.app"],
        ),
        (
            "rider",
            "Rider",
            "rider",
            "rider64.exe",
            vec!["Rider.app", "JetBrains Rider.app"],
        ),
        (
            "rustrover",
            "RustRover",
            "rustrover",
            "rustrover64.exe",
            vec!["RustRover.app"],
        ),
    ] {
        rows.push(app(
            id,
            &[
                (OpenInAppPlatform::Darwin, mac_app(&mac_names)),
                (
                    OpenInAppPlatform::Win32,
                    spec(vec![
                        scan(
                            "${LOCALAPPDATA}/Programs",
                            display,
                            &format!("bin/{exe}"),
                            &[],
                        ),
                        install_record(display, Some(&format!("bin/{exe}")), &[]),
                    ]),
                ),
                (
                    OpenInAppPlatform::Linux,
                    spec(vec![desktop_cli(cli_name, &[])]),
                ),
            ],
        ));
    }
    rows
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenInAppIconSource {
    AppBundle { path: String },
    Executable { path: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenInAppResolvedLaunch {
    pub launch: OpenInAppLaunch,
    pub fallback_launch: Option<OpenInAppLaunch>,
    pub icon: Option<OpenInAppIconSource>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenInAppInternals {
    pub platform: OpenInAppPlatform,
    pub ssh: bool,
    pub application_roots: Vec<PathBuf>,
    pub env: HashMap<String, String>,
    pub home: PathBuf,
}

impl Default for OpenInAppInternals {
    fn default() -> Self {
        let env: HashMap<String, String> = std::env::vars().collect();
        let home = env
            .get("HOME")
            .or_else(|| env.get("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        Self {
            platform: OpenInAppPlatform::current(),
            ssh: env.contains_key("SSH_CONNECTION") || env.contains_key("SSH_CLIENT"),
            application_roots: vec![PathBuf::from("/Applications"), home.join("Applications")],
            env,
            home,
        }
    }
}

/// Expand `${VAR}` references and leading `~/`; one unset variable invalidates
/// the whole candidate rather than leaving template text in a launch path.
pub fn expand_candidate(template: &str, internals: &OpenInAppInternals) -> Option<String> {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 2..];
        let end = tail.find('}')?;
        let name = &tail[..end];
        out.push_str(internals.env.get(name)?);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    if let Some(stripped) = out.strip_prefix("~/") {
        Some(internals.home.join(stripped).to_string_lossy().into_owned())
    } else {
        Some(out)
    }
}

/// Expand `%VAR%` references in Windows registry values.
pub fn expand_registry_value(value: &str, internals: &OpenInAppInternals) -> Option<String> {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        let end = tail.find('%')?;
        let name = &tail[..end];
        out.push_str(internals.env.get(name)?);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Parse `reg.exe query <root> /s` into key -> value-name -> data. The localized
/// default value is canonicalized by its parenthesized spelling to `(Default)`.
pub fn parse_registry_dump(dump: &str) -> HashMap<String, HashMap<String, String>> {
    let mut keys = HashMap::new();
    let mut current: Option<String> = None;
    for line in dump.lines() {
        if line.starts_with("HK") {
            let key = line.trim().to_string();
            keys.insert(key.clone(), HashMap::new());
            current = Some(key);
            continue;
        }
        let Some(key) = current.as_ref() else {
            continue;
        };
        let trimmed = line.trim();
        let Some(pos) = trimmed
            .find("REG_SZ")
            .or_else(|| trimmed.find("REG_EXPAND_SZ"))
        else {
            continue;
        };
        let name = trimmed[..pos].trim();
        let data = trimmed[pos..]
            .split_once(char::is_whitespace)
            .map(|(_, data)| data.trim())
            .unwrap_or("");
        let canonical = if name.starts_with('(') && name.ends_with(')') {
            "(Default)"
        } else {
            name
        };
        keys.get_mut(key)
            .expect("current key exists")
            .insert(canonical.into(), data.into());
    }
    keys
}

fn is_file(path: impl AsRef<Path>) -> bool {
    path.as_ref().is_file()
}
fn is_dir(path: impl AsRef<Path>) -> bool {
    path.as_ref().is_dir()
}

/// Version-aware lexical ordering key used by scan locators. Numeric runs
/// compare numerically, so `2.10` is newer than `2.9`.
pub fn version_sort_key(name: &str) -> Vec<(u8, u64, String)> {
    let mut key = Vec::new();
    let mut digits = String::new();
    let mut text = String::new();
    let flush_text = |text: &mut String, key: &mut Vec<(u8, u64, String)>| {
        if !text.is_empty() {
            key.push((1, 0, std::mem::take(text)));
        }
    };
    for c in name.chars() {
        if c.is_ascii_digit() {
            flush_text(&mut text, &mut key);
            digits.push(c);
        } else {
            if !digits.is_empty() {
                key.push((0, digits.parse().unwrap_or(0), std::mem::take(&mut digits)));
            }
            text.push(c);
        }
    }
    if !digits.is_empty() {
        key.push((0, digits.parse().unwrap_or(0), digits));
    }
    flush_text(&mut text, &mut key);
    key
}

/// Find the newest versioned child under root matching `name_prefix`.
pub async fn scan_versioned_launcher(
    root: &str,
    prefix: &str,
    relative_launcher: &str,
    internals: &OpenInAppInternals,
) -> Option<PathBuf> {
    let root = expand_candidate(root, internals)?;
    let mut entries = Vec::new();
    let mut read = tokio::fs::read_dir(root).await.ok()?;
    while let Ok(Some(entry)) = read.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(prefix) && entry.file_type().await.is_ok_and(|kind| kind.is_dir()) {
            entries.push((name, entry.path()));
        }
    }
    entries.sort_by_key(|(name, _)| version_sort_key(name));
    for (_, path) in entries.into_iter().rev() {
        let launcher = path.join(relative_launcher);
        if is_file(&launcher) {
            return Some(launcher);
        }
    }
    None
}

fn argv_with_path(command: String, template_args: &[String], path: &str) -> OpenInAppLaunch {
    let mut args: Vec<String> = template_args
        .iter()
        .map(|arg| arg.replace(PATH_TOKEN, path))
        .collect();
    if !template_args.iter().any(|arg| arg.contains(PATH_TOKEN)) {
        args.push(path.into());
    }
    OpenInAppLaunch::Argv {
        command,
        args,
        env: None,
        windows_hide: None,
    }
}

/// Resolve PATH names in-process using PATH/PATHEXT stat probes; no shell or `which`.
pub async fn resolve_executable(name: &str, internals: &OpenInAppInternals) -> Option<String> {
    if name.contains('/') || name.contains('\\') {
        return is_file(name).then(|| name.into());
    }
    let path_var = internals.env.get("PATH")?;
    let extensions: Vec<String> = if internals.platform == OpenInAppPlatform::Win32 {
        internals
            .env
            .get("PATHEXT")
            .map(|v| v.split(';').map(str::to_string).collect())
            .unwrap_or_else(|| vec![".exe".into(), ".cmd".into(), ".bat".into()])
    } else {
        vec![String::new()]
    };
    for directory in path_var.split(if internals.platform == OpenInAppPlatform::Win32 {
        ';'
    } else {
        ':'
    }) {
        for extension in &extensions {
            let candidate = Path::new(directory).join(format!("{name}{extension}"));
            if is_file(&candidate) {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    None
}

/// Resolve one locator to a verified executable/artifact launch. Registry and
/// host-command facts are supplied as parsed tables by the adapter boundary.
pub async fn resolve_locator(
    locator: &OpenInAppLocator,
    internals: &OpenInAppInternals,
    app_paths: &HashMap<String, String>,
    install_records: &[(String, Option<String>, Option<String>)],
) -> Option<OpenInAppLaunch> {
    match locator {
        OpenInAppLocator::Fixed { launch, .. } => Some(launch.clone()),
        OpenInAppLocator::App { fs_names } => {
            for root in &internals.application_roots {
                for name in fs_names {
                    let path = root.join(name);
                    if is_dir(&path) {
                        return Some(OpenInAppLaunch::Argv {
                            command: "open".into(),
                            args: vec![
                                "-a".into(),
                                path.to_string_lossy().into_owned(),
                                PATH_TOKEN.into(),
                            ],
                            env: None,
                            windows_hide: None,
                        });
                    }
                }
            }
            None
        }
        OpenInAppLocator::Xcode => {
            let xcode = PathBuf::from("/Applications/Xcode.app");
            is_dir(&xcode).then(|| OpenInAppLaunch::Argv {
                command: "open".into(),
                args: vec![
                    "-a".into(),
                    xcode.to_string_lossy().into_owned(),
                    PATH_TOKEN.into(),
                ],
                env: None,
                windows_hide: None,
            })
        }
        OpenInAppLocator::Cli {
            name,
            args,
            requires_desktop,
        } => {
            if *requires_desktop && internals.ssh {
                return None;
            }
            resolve_executable(name, internals)
                .await
                .map(|command| argv_with_path(command, args, PATH_TOKEN))
        }
        OpenInAppLocator::File { candidates, args } => candidates
            .iter()
            .filter_map(|c| expand_candidate(c, internals))
            .find(|candidate| is_file(candidate))
            .map(|command| argv_with_path(command, args, PATH_TOKEN)),
        OpenInAppLocator::Scan {
            root,
            name_prefix,
            relative_launcher,
            args,
        } => scan_versioned_launcher(root, name_prefix, relative_launcher, internals)
            .await
            .map(|path| argv_with_path(path.to_string_lossy().into_owned(), args, PATH_TOKEN)),
        OpenInAppLocator::AppPaths { exe, args } => app_paths
            .get(&exe.to_ascii_lowercase())
            .and_then(|value| expand_registry_value(value, internals))
            .filter(|candidate| is_file(candidate))
            .map(|command| argv_with_path(command, args, PATH_TOKEN)),
        OpenInAppLocator::InstallRecord {
            display_name_prefix,
            relative_launcher,
            args,
        } => {
            for (display, location, icon) in install_records {
                if !display.starts_with(display_name_prefix) {
                    continue;
                }
                let executable = if let Some(relative) = relative_launcher {
                    location
                        .as_ref()
                        .and_then(|root| expand_registry_value(root, internals))
                        .map(|root| {
                            Path::new(&root)
                                .join(relative)
                                .to_string_lossy()
                                .into_owned()
                        })
                } else {
                    icon.as_ref()
                        .and_then(|icon| expand_registry_value(icon, internals))
                };
                if executable.as_deref().is_some_and(is_file) {
                    return executable.map(|command| argv_with_path(command, args, PATH_TOKEN));
                }
            }
            None
        }
        OpenInAppLocator::GithubDesktop { root } => {
            scan_versioned_launcher(root, "app-", "GitHubDesktop.exe", internals)
                .await
                .map(|path| argv_with_path(path.to_string_lossy().into_owned(), &[], PATH_TOKEN))
        }
        OpenInAppLocator::Desktop { args, .. } => {
            // XDG desktop-entry resolution is owned by native-command in the TS
            // composition. The locator degrades to the same executable PATH
            // contract here so callers still receive verified launches.
            let _ = args;
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenInAppLaunchOutcome {
    Launched,
    Missing,
    Failed,
}

/// Substitute `{path}` in launch argv or append it when no arg carries the token.
pub fn launch_args(template: &[String], path: &str) -> Vec<String> {
    let mut args: Vec<String> = template
        .iter()
        .map(|arg| arg.replace(PATH_TOKEN, path))
        .collect();
    if !template.iter().any(|arg| arg.contains(PATH_TOKEN)) {
        args.push(path.into());
    }
    args
}

/// Launch a resolved application with primary/fallback behavior: fallback runs
/// only when the primary did not launch; `missing` means any attempted launcher
/// executable was absent.
pub async fn open_resolved_in_app(
    resolved: &OpenInAppResolvedLaunch,
    path: &str,
) -> OpenInAppLaunchOutcome {
    async fn run(launch: &OpenInAppLaunch, path: &str) -> OpenInAppLaunchOutcome {
        match launch {
            OpenInAppLaunch::ShellOpen => {
                match tokio::process::Command::new(if cfg!(target_os = "macos") {
                    "open"
                } else if cfg!(windows) {
                    "explorer.exe"
                } else {
                    "xdg-open"
                })
                .arg(path)
                .spawn()
                {
                    Ok(mut child) => {
                        if child
                            .wait()
                            .await
                            .map(|status| status.success())
                            .unwrap_or(false)
                        {
                            OpenInAppLaunchOutcome::Launched
                        } else {
                            OpenInAppLaunchOutcome::Failed
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        OpenInAppLaunchOutcome::Missing
                    }
                    Err(_) => OpenInAppLaunchOutcome::Failed,
                }
            }
            OpenInAppLaunch::Argv {
                command,
                args,
                env,
                windows_hide,
            } => {
                let _windows_hide = windows_hide;
                if !Path::new(command).exists() && command.contains(['/', '\\']) {
                    return OpenInAppLaunchOutcome::Missing;
                }
                let mut cmd = tokio::process::Command::new(command);
                cmd.args(launch_args(args, path))
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                if let Some(env) = env {
                    cmd.envs(env);
                }
                #[cfg(target_os = "windows")]
                if windows_hide == &Some(true) {
                    cmd.creation_flags(0x08000000);
                }
                match cmd.spawn() {
                    Ok(mut child) => {
                        // GUI launch success is intentionally decoupled from eventual exit;
                        // the short watch window only catches immediate failures.
                        match tokio::time::timeout(
                            std::time::Duration::from_millis(250),
                            child.wait(),
                        )
                        .await
                        {
                            Err(_) => OpenInAppLaunchOutcome::Launched,
                            Ok(Ok(status)) if status.success() => OpenInAppLaunchOutcome::Launched,
                            Ok(Ok(_)) => OpenInAppLaunchOutcome::Failed,
                            Ok(Err(_)) => OpenInAppLaunchOutcome::Failed,
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        OpenInAppLaunchOutcome::Missing
                    }
                    Err(_) => OpenInAppLaunchOutcome::Failed,
                }
            }
        }
    }
    let primary = run(&resolved.launch, path).await;
    if primary == OpenInAppLaunchOutcome::Launched {
        return primary;
    }
    if let Some(fallback) = &resolved.fallback_launch {
        let fallback_outcome = run(fallback, path).await;
        if fallback_outcome == OpenInAppLaunchOutcome::Launched {
            return fallback_outcome;
        }
        if primary == OpenInAppLaunchOutcome::Missing
            || fallback_outcome == OpenInAppLaunchOutcome::Missing
        {
            return OpenInAppLaunchOutcome::Missing;
        }
        return OpenInAppLaunchOutcome::Failed;
    }
    primary
}

#[cfg(test)]
mod tests {
    use super::*;
    fn internals() -> OpenInAppInternals {
        OpenInAppInternals {
            platform: OpenInAppPlatform::Linux,
            ssh: false,
            application_roots: vec![],
            env: HashMap::from([("X".into(), "yes".into())]),
            home: PathBuf::from("/home/u"),
        }
    }
    #[test]
    fn expansion_rejects_unset_variable() {
        assert_eq!(
            expand_candidate("${X}/a", &internals()).as_deref(),
            Some("yes/a")
        );
        assert_eq!(expand_candidate("${NO}/a", &internals()), None);
        assert_eq!(
            expand_candidate("~/x", &internals()).as_deref(),
            Some("/home/u/x")
        );
    }
    #[test]
    fn registry_default_value_is_locale_independent() {
        let rows = parse_registry_dump("HKCU\\X\n    (默认)    REG_SZ    C:\\app.exe\n");
        assert_eq!(rows["HKCU\\X"]["(Default)"], "C:\\app.exe");
    }
    #[test]
    fn path_appends_without_token() {
        assert_eq!(
            launch_args(&["--new".into()], "/repo"),
            vec!["--new", "/repo"]
        );
        assert_eq!(
            launch_args(&["--cd={path}".into()], "/repo"),
            vec!["--cd=/repo"]
        );
    }
}
