mod interactive;

pub use interactive::{
    InteractiveChild, InteractiveProvider, InteractiveRead, InteractiveWrite, ManagedProcess,
};

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};

pub use crate::{
    CancellationToken, ExecutionProvider, OutputChunk, OutputRead, OutputStream, OutputTail,
    ProcessOutcome, ProcessWait, RunningProcess, SpawnSpec, StopReason,
};

pub const DSH_ENV_PREFIX: &str = "DSH_";
pub const SUBPROCESS_CONTROL_ENV: &str = "DSH_SUBPROCESS_CONTROL";
pub const SUBPROCESS_CONTROL_FD: i32 = 7;

fn retain_ambient(key: &OsStr) -> bool {
    let key = key.to_string_lossy().to_ascii_uppercase();
    !key.starts_with(DSH_ENV_PREFIX)
        && !["KEY", "PASSWORD", "SECRET", "TOKEN"]
            .iter()
            .any(|part| key.contains(part))
}

pub fn scrubbed_parent_env() -> BTreeMap<OsString, OsString> {
    std::env::vars_os()
        .filter(|(key, _)| retain_ambient(key))
        .collect()
}

pub fn merge_child_env(
    mut base: BTreeMap<OsString, OsString>,
    overrides: impl IntoIterator<Item = (OsString, Option<OsString>)>,
) -> BTreeMap<OsString, OsString> {
    for (key, value) in overrides {
        #[cfg(windows)]
        base.retain(|candidate, _| {
            !candidate
                .to_string_lossy()
                .eq_ignore_ascii_case(&key.to_string_lossy())
        });
        match value {
            Some(value) => {
                base.insert(key, value);
            }
            None => {
                base.remove(&key);
            }
        }
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_keys_are_scrubbed_case_insensitively_and_explicit_overrides_are_preserved() {
        for key in ["myKey", "password", "old_secret", "API_TOKEN", "dsh_tool"] {
            assert!(!retain_ambient(OsStr::new(key)));
        }
        assert!(retain_ambient(OsStr::new("PATH")));
        let env = merge_child_env(
            BTreeMap::from([(OsString::from("PATH"), OsString::from("old"))]),
            [
                (OsString::from("PATH"), None),
                (OsString::from("DSH_TOOL"), Some(OsString::from("current"))),
            ],
        );
        assert_eq!(
            env,
            BTreeMap::from([(OsString::from("DSH_TOOL"), OsString::from("current"))])
        );
        assert!(merge_child_env(BTreeMap::new(), []).is_empty());
    }
}
