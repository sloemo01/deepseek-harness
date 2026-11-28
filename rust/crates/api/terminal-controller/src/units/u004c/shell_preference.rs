//! Browser-local shell preference; Host discovery decides whether the saved path is usable.

use super::storage::KeyValueStorage;

pub const SHELL_PREFERENCE_KEY: &str = "dsh.terminal.shell";

/// Read the browser preference; storage unavailability is a miss.
pub fn preferred_shell(storage: &dyn KeyValueStorage) -> Option<String> {
    storage.get(SHELL_PREFERENCE_KEY)
}

/// Remember the selected shell without making storage a startup dependency.
pub fn remember_shell(storage: &dyn KeyValueStorage, path: &str) {
    let _ = storage.set(SHELL_PREFERENCE_KEY, path);
}
