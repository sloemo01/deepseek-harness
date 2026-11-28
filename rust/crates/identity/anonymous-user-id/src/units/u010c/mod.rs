//! Migration unit `u010c` for `packages/identity/anonymous-user-id`.
//!
//! Per-harness-home anonymous UUID persistence with process-lifetime memoization,
//! exclusive-create cross-process convergence, corrupt-file recovery, and
//! best-effort persistence when the home is unwritable.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::uuid::Uuid;

pub const ANONYMOUS_USER_ID_FILE_NAME: &str = ".anonymous-user-id";

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AnonymousUserId(String);

impl AnonymousUserId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for AnonymousUserId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn resolve_dsh_home() -> PathBuf {
    if let Some(value) = std::env::var_os("DSH_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(value);
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".dsh")
}

fn valid_uuid(value: &str) -> bool {
    Uuid::parse_str(value).is_ok()
}

fn read_persisted_id(file: &Path) -> Option<AnonymousUserId> {
    let text = std::fs::read_to_string(file).ok()?;
    let value = text.trim();
    valid_uuid(value).then(|| AnonymousUserId(value.to_owned()))
}

fn memo() -> &'static Mutex<HashMap<PathBuf, AnonymousUserId>> {
    static MEMO: OnceLock<Mutex<HashMap<PathBuf, AnonymousUserId>>> = OnceLock::new();
    MEMO.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Return the harness home's anonymous user id, creating and persisting one on
/// first use. A concurrent first launch is settled by exclusive-create; the
/// loser rereads the winner. Persistence failure never blocks the process-local id.
pub fn get_or_create_anonymous_user_id() -> AnonymousUserId {
    get_or_create_anonymous_user_id_in(resolve_dsh_home(), || Uuid::new_v4().to_string())
}

/// Testable path/generator seam preserving the same behavior.
pub fn get_or_create_anonymous_user_id_in(
    home: PathBuf,
    generate: impl FnOnce() -> String,
) -> AnonymousUserId {
    let file = home.join(ANONYMOUS_USER_ID_FILE_NAME);
    if let Some(cached) = memo()
        .lock()
        .expect("anonymous id memo poisoned")
        .get(&file)
    {
        return cached.clone();
    }
    let mut id = read_persisted_id(&file);
    if id.is_none() {
        let created = generate();
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
        {
            Ok(mut handle) => {
                use std::io::Write;
                if writeln!(handle, "{created}").is_ok() {
                    id = Some(AnonymousUserId(created.clone()));
                }
            }
            Err(_) => {
                id = read_persisted_id(&file);
                if id.is_none() {
                    // Corrupt pre-existing file or non-EEXIST write failure: overwrite best-effort,
                    // but keep the fresh process id even when the home is unwritable.
                    let _ = std::fs::write(&file, format!("{created}\n"));
                    id = Some(AnonymousUserId(created));
                }
            }
        }
    }
    let id = id.expect("created or read");
    memo()
        .lock()
        .expect("anonymous id memo poisoned")
        .insert(file, id.clone());
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_and_memoizes() {
        let root = std::env::temp_dir().join(format!("dsh-anonymous-test-{}", Uuid::new_v4()));
        let first = get_or_create_anonymous_user_id_in(root.clone(), || Uuid::new_v4().to_string());
        let second =
            get_or_create_anonymous_user_id_in(root.clone(), || Uuid::new_v4().to_string());
        assert_eq!(first, second);
        assert_eq!(
            std::fs::read_to_string(root.join(ANONYMOUS_USER_ID_FILE_NAME))
                .unwrap()
                .trim(),
            first.as_str()
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
