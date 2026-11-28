//! Harness-home anonymous identity needed for the OTLP resource.
//!
//! INTEGRATION POINT (`dsh-anonymous-user-id`): this local implementation is the
//! narrow behavior consumed by the backend until that owning migration unit is
//! available. It preserves the persistence contract: one bare UUID line in
//! `.anonymous-user-id` under `$DSH_HOME` or `~/.dsh`, memoized per path.

use std::{
    collections::HashMap,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use dsh_prelude::uuid::Uuid;

pub const ANONYMOUS_USER_ID_FILE_NAME: &str = ".anonymous-user-id";
pub const DSH_HOME_ENV: &str = "DSH_HOME";

fn memo() -> &'static Mutex<HashMap<PathBuf, String>> {
    static MEMO: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    MEMO.get_or_init(|| Mutex::new(HashMap::new()))
}

fn home_dir() -> PathBuf {
    if let Some(home) = env::var_os("HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(home);
    }
    if let Some(home) = env::var_os("USERPROFILE").filter(|value| !value.is_empty()) {
        return PathBuf::from(home);
    }
    let drive = env::var_os("HOMEDRIVE");
    let path = env::var_os("HOMEPATH");
    if let (Some(drive), Some(path)) = (drive, path) {
        return PathBuf::from(drive).join(path);
    }
    PathBuf::from(".")
}

fn absolutize(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        return path;
    }
    env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(path)
}

/// Resolve the harness home: nonblank `$DSH_HOME`, otherwise `~/.dsh`.
pub fn resolve_dsh_home() -> PathBuf {
    let selected = env::var_os(DSH_HOME_ENV)
        .filter(|value| !value.to_string_lossy().trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".dsh"));
    absolutize(selected)
}

fn read_persisted_id(file: &Path) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    let value = text.trim();
    Uuid::parse_str(value).ok()?;
    Some(value.to_owned())
}

/// Return the harness home's anonymous user id, creating and persisting one on first use.
/// Persistence failure is best-effort and never blocks telemetry construction.
pub fn get_or_create_anonymous_user_id() -> String {
    let file = resolve_dsh_home().join(ANONYMOUS_USER_ID_FILE_NAME);
    if let Some(cached) = memo()
        .lock()
        .expect("anonymous user id memo poisoned")
        .get(&file)
    {
        return cached.clone();
    }

    let mut id = read_persisted_id(&file);
    if id.is_none() {
        let created = Uuid::new_v4().to_string();
        if let Some(parent) = file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let exclusive = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
            .and_then(|mut handle| writeln!(handle, "{created}"));
        if exclusive.is_ok() {
            id = Some(created.clone());
        } else {
            id = read_persisted_id(&file);
            if id.is_none() {
                let _ = fs::write(&file, format!("{created}\n"));
                id = Some(created);
            }
        }
    }
    let id = id.expect("fresh anonymous user id always exists in memory");
    memo()
        .lock()
        .expect("anonymous user id memo poisoned")
        .insert(file, id.clone());
    id
}
