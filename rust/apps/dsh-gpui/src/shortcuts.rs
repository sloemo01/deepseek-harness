//! Keyboard-shortcut service integration for the native GPUI shell.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, RwLock, mpsc};

use dsh_client_shortcuts::units::u144a::{
    self as service, BindingIssue, PhysicalModifier, ShortcutBinding, ShortcutCommand,
    ShortcutCommandId, ShortcutConfigError, ShortcutConfigSnapshot, ShortcutConfigStatus,
    ShortcutEdit, ShortcutFixedCommand, ShortcutFixedGroup, ShortcutModifier, ShortcutPlatform,
    ShortcutResolution, ShortcutRuntime, ShortcutStorage, binding_issue, normalize_binding,
    overlapping_bindings, present_binding, shortcut_profile,
};
use dsh_client_store::units::u139b::ObservableSnapshot;
use dsh_client_ui_shortcuts::units::u142c::{
    self as ui, Chord, ConfigState, ConfigStatus, ReadError, Row, SaveResult, Snapshot,
};
use dsh_ui_prelude::{Catalog, Locale};
use serde_json::Value;

use crate::HostEvent;

pub struct ShortcutSystem {
    pub registry: Arc<service::ShortcutRegistry>,
    pub persistence: Arc<service::ShortcutPersistence>,
    pub copy: Arc<RwLock<Catalog>>,
}

fn message(catalog: &Arc<RwLock<Catalog>>, key: &'static str) -> String {
    catalog
        .read()
        .expect("shortcut copy catalog poisoned")
        .lookup("shortcuts", key)
        .unwrap_or(key)
        .to_owned()
}

/// Match Electron's scoped application userData directory. The development override is
/// retained so test isolation uses the same contract as the desktop launcher.
pub fn user_data_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("DSH_DESKTOP_USER_DATA_DIR") {
        return PathBuf::from(path);
    }
    let scoped = PathBuf::from("@deepseek-ai").join("dsh-desktop");
    #[cfg(target_os = "macos")]
    {
        return std::env::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Library/Application Support")
            .join(scoped);
    }
    #[cfg(target_os = "windows")]
    {
        let root = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|home| home.join("AppData/Roaming")))
            .unwrap_or_else(|| PathBuf::from("."));
        return root.join(scoped);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let root = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|home| home.join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        return root.join(scoped);
    }
}

/// Desktop shortcut documents are user credentials-adjacent preferences. Keep the
/// containing directory at 0700 and every newly written document at 0600, as the
/// Electron atomic writer does, while preserving same-directory rename atomicity.
struct DesktopShortcutFileStorage {
    path: PathBuf,
    write_lock: tokio::sync::Mutex<()>,
}

impl DesktopShortcutFileStorage {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            write_lock: tokio::sync::Mutex::new(()),
        }
    }
}

#[async_trait::async_trait]
impl ShortcutStorage for DesktopShortcutFileStorage {
    async fn read(&self) -> Result<Option<String>, String> {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || match std::fs::read_to_string(path) {
            Ok(raw) => Ok(Some(raw)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        })
        .await
        .map_err(|error| error.to_string())?
    }

    async fn write(&self, raw: &str) -> Result<(), String> {
        let path = self.path.clone();
        let raw = raw.to_owned();
        let _guard = self.write_lock.lock().await;
        tokio::task::spawn_blocking(move || {
            let file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("keybindings.json");
            let temporary = path.with_file_name(format!("{file_name}.tmp"));
            if let Some(parent) = path.parent() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    std::fs::DirBuilder::new()
                        .recursive(true)
                        .mode(0o700)
                        .create(parent)
                        .map_err(|error| error.to_string())?;
                }
                #[cfg(not(unix))]
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            {
                use std::io::Write;
                let mut options = std::fs::OpenOptions::new();
                options.create(true).truncate(true).write(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut file = options
                    .open(&temporary)
                    .map_err(|error| error.to_string())?;
                file.write_all(raw.as_bytes())
                    .map_err(|error| error.to_string())?;
                file.sync_all().map_err(|error| error.to_string())?;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))
                    .map_err(|error| error.to_string())?;
            }
            std::fs::rename(&temporary, &path).map_err(|error| error.to_string())?;
            Ok(())
        })
        .await
        .map_err(|error| error.to_string())?
    }
}

fn binding_with(code: &str, modifiers: &[ShortcutModifier]) -> ShortcutBinding {
    ShortcutBinding {
        code: code.into(),
        second_code: None,
        modifiers: modifiers.to_vec(),
    }
}

fn binding(code: &str) -> ShortcutBinding {
    binding_with(code, &[ShortcutModifier::Primary])
}

fn fixed_binding(chord: &Chord) -> ShortcutBinding {
    ShortcutBinding {
        code: chord.code.clone(),
        second_code: chord.second_code.clone(),
        modifiers: chord
            .modifiers
            .iter()
            .map(|modifier| match modifier {
                ui::Modifier::Control => ShortcutModifier::Control,
                ui::Modifier::Alt => ShortcutModifier::Alt,
                ui::Modifier::Shift => ShortcutModifier::Shift,
                ui::Modifier::Meta => ShortcutModifier::Meta,
            })
            .collect(),
    }
}

/// Register the command owned by the shortcut reference plus its fixed menu reservations.
pub fn create_registry(
    locale: Locale,
    events: mpsc::Sender<HostEvent>,
) -> (Arc<service::ShortcutRegistry>, Arc<RwLock<Catalog>>) {
    let copy = Arc::new(RwLock::new(Catalog::new(locale)));
    let registry = Arc::new(service::ShortcutRegistry::new(
        ShortcutRuntime::Desktop,
        ShortcutPlatform::current(),
        Some(service::initial_shortcut_config()),
    ));
    for fixed in ui::fixed_commands(locale) {
        let label_catalog = Arc::clone(&copy);
        let label_key = fixed.label_key;
        let command = ShortcutFixedCommand {
            id: ShortcutCommandId::from(fixed.id),
            label: Arc::new(move || message(&label_catalog, label_key)),
            keys: fixed.keys.iter().map(|key| (*key).to_owned()).collect(),
            bindings: fixed.bindings.iter().map(fixed_binding).collect(),
            group: match fixed.group {
                ui::Group::Application => ShortcutFixedGroup::Application,
                ui::Group::Input => ShortcutFixedGroup::Input,
                ui::Group::Menus => ShortcutFixedGroup::Menus,
                ui::Group::Approval => ShortcutFixedGroup::Approval,
            },
        };
        let _ = registry
            .register_fixed(command)
            .unwrap_or_else(|error| panic!("register fixed shortcut: {error}"));
    }

    let label_catalog = Arc::clone(&copy);
    let mut defaults = BTreeMap::new();
    for profile in [
        "desktop:macos",
        "desktop:windows",
        "desktop:linux",
        "web:macos",
        "web:windows",
        "web:linux",
    ] {
        defaults.insert(profile.to_owned(), binding("Slash"));
    }
    let resolve_events = events.clone();
    let command = ShortcutCommand {
        id: ShortcutCommandId::from("shortcuts.open"),
        label: Arc::new(move || message(&label_catalog, "open")),
        aliases: vec!["shortcuts".into(), "keyboard shortcuts".into()],
        defaults,
        regions: vec![
            service::ShortcutRegion::Page,
            service::ShortcutRegion::Editable,
            service::ShortcutRegion::Terminal,
        ],
        modals: vec!["settings".into(), "shortcuts".into()],
        resolve: Arc::new(move |_context| {
            let events = resolve_events.clone();
            ShortcutResolution::handled(move || {
                let _ = events.send(HostEvent {
                    method: "shortcuts/open",
                    result: Ok(Value::Null),
                });
            })
        }),
    };
    let _ = registry
        .register(command)
        .unwrap_or_else(|error| panic!("register shortcuts.open: {error}"));

    let settings_label_catalog = Arc::clone(&copy);
    let mut settings_defaults = BTreeMap::new();
    for profile in ["desktop:macos", "desktop:windows", "desktop:linux"] {
        settings_defaults.insert(profile.to_owned(), binding("Comma"));
    }
    for profile in ["web:macos", "web:windows"] {
        settings_defaults.insert(
            profile.to_owned(),
            binding_with("Comma", &[ShortcutModifier::Primary, ShortcutModifier::Alt]),
        );
    }
    let settings_events = events;
    let settings_command = ShortcutCommand {
        id: ShortcutCommandId::from("settings.open"),
        label: Arc::new(move || {
            settings_label_catalog
                .read()
                .expect("shortcut copy catalog poisoned")
                .lookup("settings", "shortcut.open")
                .unwrap_or("Open settings")
                .to_owned()
        }),
        aliases: vec!["settings".into(), "preferences".into()],
        defaults: settings_defaults,
        regions: vec![
            service::ShortcutRegion::Page,
            service::ShortcutRegion::Editable,
            service::ShortcutRegion::Terminal,
        ],
        modals: vec!["settings".into()],
        resolve: Arc::new(move |context| {
            if context
                .modal
                .as_ref()
                .is_some_and(|modal| modal != "settings")
            {
                return ShortcutResolution::Blocked {
                    reason: "modal".into(),
                };
            }
            let close = context.modal.as_deref() == Some("settings");
            let events = settings_events.clone();
            ShortcutResolution::handled(move || {
                let _ = events.send(HostEvent {
                    method: if close {
                        "settings/close-shortcut"
                    } else {
                        "settings/open-shortcut"
                    },
                    result: Ok(Value::Null),
                });
            })
        }),
    };
    let _ = registry
        .register(settings_command)
        .unwrap_or_else(|error| panic!("register settings.open: {error}"));
    (registry, copy)
}

/// Create the single-writer file-backed desktop preference coordinator.
pub fn create_persistence(
    registry: Arc<service::ShortcutRegistry>,
    events: mpsc::Sender<HostEvent>,
) -> Arc<service::ShortcutPersistence> {
    let platform = registry.platform;
    let publish = move |snapshot: service::ShortcutConfigSnapshot| {
        let result = serde_json::to_value(snapshot)
            .map_err(|error| format!("serialize shortcut configuration: {error}"));
        let _ = events.send(HostEvent {
            method: "shortcuts/config",
            result,
        });
    };
    let persistence = Arc::new(service::ShortcutPersistence::new(
        Arc::new(DesktopShortcutFileStorage::new(
            user_data_dir().join("keybindings.json"),
        )),
        ShortcutRuntime::Desktop,
        platform,
        false,
        publish,
    ));
    persistence.set_definitions(Some(registry.definitions()));
    persistence
}

pub fn binding_from_chord(chord: &Chord) -> ShortcutBinding {
    fixed_binding(chord)
}

pub fn normalized_from_chord(
    chord: &Chord,
    platform: ShortcutPlatform,
) -> Result<service::NormalizedBinding, String> {
    normalize_binding(&binding_from_chord(chord), platform)
}

pub fn describe_chord(chord: &Chord, platform: ShortcutPlatform) -> String {
    normalized_from_chord(chord, platform)
        .map(|binding| present_binding(Some(&binding), platform).keys.concat())
        .unwrap_or_default()
}

fn issue_key(issue: BindingIssue) -> &'static str {
    match issue {
        BindingIssue::Reserved => "reserved",
        BindingIssue::UnsupportedBrowser => "unsupported-browser",
        BindingIssue::ModifierRequired => "modifier-required",
        BindingIssue::UnsupportedKey => "unsupported-key",
    }
}

/// Validate a recorder candidate against the live catalog in the same order as the service.
pub fn validate_chord(
    registry: &service::ShortcutRegistry,
    chord: &Chord,
) -> (Option<&'static str>, Vec<String>) {
    let platform = registry.platform;
    let Ok(normalized) = normalized_from_chord(chord, platform) else {
        return (Some("unsupported-key"), Vec::new());
    };
    let issue = binding_issue(&normalized, registry.runtime, platform).map(issue_key);
    let mut conflicts: Vec<String> = registry
        .catalog()
        .into_iter()
        .filter(|row| {
            row.binding
                .as_ref()
                .is_some_and(|binding| overlapping_bindings(binding, &normalized))
        })
        .map(|row| row.id.0)
        .collect();
    conflicts.extend(
        registry
            .fixed_catalog
            .get_snapshot()
            .into_iter()
            .filter(|row| {
                row.bindings
                    .iter()
                    .any(|binding| overlapping_bindings(binding, &normalized))
            })
            .map(|row| row.id.0),
    );
    (issue, conflicts)
}

fn ui_status(status: ShortcutConfigStatus) -> ConfigStatus {
    match status {
        ShortcutConfigStatus::Loading => ConfigStatus::Loading,
        ShortcutConfigStatus::Ready => ConfigStatus::Ready,
        ShortcutConfigStatus::Unreadable => ConfigStatus::Unreadable,
    }
}

fn ui_error(error: Option<ShortcutConfigError>) -> Option<ReadError> {
    error.map(|error| match error {
        ShortcutConfigError::Read => ReadError::Read,
        ShortcutConfigError::Invalid => ReadError::Invalid,
        ShortcutConfigError::Future => ReadError::Future,
    })
}

pub fn config_state(snapshot: &ShortcutConfigSnapshot) -> ConfigState {
    ConfigState {
        status: ui_status(snapshot.status),
        error: ui_error(snapshot.error),
        using_defaults: snapshot.using_defaults,
    }
}

/// Project the service catalog and accepted configuration into the native reference view.
pub fn snapshot(registry: &service::ShortcutRegistry) -> Snapshot {
    let config = registry.config();
    let mut rows: Vec<Row> = registry
        .catalog()
        .into_iter()
        .map(|row| {
            Row::catalog(
                row.id.0,
                row.label,
                row.keys,
                row.aliases,
                row.aria,
                row.modified,
                row.binding.is_some(),
            )
        })
        .collect();
    rows.extend(
        registry
            .fixed_catalog
            .get_snapshot()
            .into_iter()
            .map(|row| {
                Row::fixed(
                    row.id.0,
                    row.label,
                    match row.group {
                        ShortcutFixedGroup::Application => ui::Group::Application,
                        ShortcutFixedGroup::Input => ui::Group::Input,
                        ShortcutFixedGroup::Menus => ui::Group::Menus,
                        ShortcutFixedGroup::Approval => ui::Group::Approval,
                    },
                    row.keys,
                )
            }),
    );
    rows.sort_by(|left, right| ui::row_sort_key(&left.id).cmp(&ui::row_sort_key(&right.id)));
    let profile = shortcut_profile(registry.runtime, registry.platform);
    let modified_count = config
        .document
        .profiles
        .get(&profile)
        .map_or(0, BTreeMap::len);
    Snapshot {
        rows,
        revision: config.sequence,
        status: ui_status(config.status),
        error: ui_error(config.error),
        using_defaults: config.using_defaults,
        modified_count,
    }
}

pub fn fingerprint(snapshot: &Snapshot, locale: Locale) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    locale.code().hash(&mut hasher);
    snapshot.revision.hash(&mut hasher);
    match snapshot.status {
        ConfigStatus::Loading => 0u8.hash(&mut hasher),
        ConfigStatus::Ready => 1u8.hash(&mut hasher),
        ConfigStatus::Unreadable => 2u8.hash(&mut hasher),
    }
    snapshot
        .error
        .map(|error| match error {
            ReadError::Read => 0u8,
            ReadError::Invalid => 1u8,
            ReadError::Future => 2u8,
        })
        .hash(&mut hasher);
    snapshot.using_defaults.hash(&mut hasher);
    snapshot.modified_count.hash(&mut hasher);
    snapshot.rows.len().hash(&mut hasher);
    for row in &snapshot.rows {
        row.id.hash(&mut hasher);
        row.label.hash(&mut hasher);
        row.group.key().hash(&mut hasher);
        row.keys.hash(&mut hasher);
        row.aliases.hash(&mut hasher);
        row.aria.hash(&mut hasher);
        row.editable.hash(&mut hasher);
        row.modified.hash(&mut hasher);
        row.has_binding.hash(&mut hasher);
    }
    hasher.finish()
}

pub fn edit_for_write(write: &ui::Write) -> ShortcutEdit {
    match write {
        ui::Write::Set { id, binding, .. } => ShortcutEdit::Set {
            id: ShortcutCommandId(id.clone()),
            binding: binding.as_ref().map(binding_from_chord),
        },
        ui::Write::Reset { id, .. } => ShortcutEdit::Reset {
            id: ShortcutCommandId(id.clone()),
        },
        ui::Write::ResetAll { .. } => ShortcutEdit::ResetAll,
    }
}

pub fn save_result(result: service::ShortcutSaveResult) -> SaveResult {
    match result.status {
        service::ShortcutSaveStatus::Saved => SaveResult::Saved,
        service::ShortcutSaveStatus::Stale => SaveResult::Stale,
        service::ShortcutSaveStatus::Unreadable => {
            SaveResult::Unreadable(config_state(&result.snapshot))
        }
        service::ShortcutSaveStatus::WriteFailed => SaveResult::WriteFailed,
        service::ShortcutSaveStatus::NotReady => SaveResult::NotReady,
        service::ShortcutSaveStatus::Conflict => SaveResult::Conflict {
            issue: result.issue.map(issue_key),
            conflicts: result.conflicts.into_iter().map(|id| id.0).collect(),
        },
    }
}

pub fn ui_platform(platform: ShortcutPlatform) -> ui::Platform {
    match platform {
        ShortcutPlatform::Macos => ui::Platform::Mac,
        ShortcutPlatform::Windows => ui::Platform::Windows,
        ShortcutPlatform::Linux => ui::Platform::Linux,
    }
}
