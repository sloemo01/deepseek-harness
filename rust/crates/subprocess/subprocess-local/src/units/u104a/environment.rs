//! Canonical child-environment scrubbing shared by local spawners.

use std::collections::BTreeMap;

pub const DSH_ENV_PREFIX: &str = "DSH_";

/// Whether a name is credential-shaped (`KEY`, `PASSWORD`, `SECRET`, or
/// `TOKEN`, ASCII case-insensitive). Deliberately supplied explicit entries
/// merge after this scrub and therefore survive.
pub fn sensitive_env_name(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    ["KEY", "PASSWORD", "SECRET", "TOKEN"]
        .iter()
        .any(|needle| upper.contains(needle))
}

/// Scrub one ambient environment: credential-shaped names and every `DSH_*`
/// name are removed case-insensitively. `PATH`, `HOME`, locale, and proxy
/// variables survive.
pub fn scrub_env(
    parent: impl IntoIterator<Item = (String, String)>,
) -> BTreeMap<String, String> {
    parent
        .into_iter()
        .filter(|(key, _)| {
            !sensitive_env_name(key) && !key.to_ascii_uppercase().starts_with(DSH_ENV_PREFIX)
        })
        .collect()
}

/// The current process's canonical child base environment.
pub fn scrubbed_parent_env() -> BTreeMap<String, String> {
    scrub_env(std::env::vars())
}

/// Merge explicit target environment entries over the scrubbed parent. On
/// Windows environment names are case-insensitive, so an explicit entry first
/// removes every inherited spelling of that name; POSIX preserves exact names.
pub fn child_env(
    extra: impl IntoIterator<Item = (String, String)>,
    windows: bool,
) -> BTreeMap<String, String> {
    let mut env = scrubbed_parent_env();
    for (key, value) in extra {
        if windows {
            let normalized = key.to_ascii_uppercase();
            env.retain(|inherited, _| inherited.to_ascii_uppercase() != normalized);
        }
        env.insert(key, value);
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_matches_credentials_and_dsh_case_insensitively() {
        let env = scrub_env([
            ("PATH".into(), "/bin".into()),
            ("DEEPSEEK_API_KEY".into(), "secret".into()),
            ("my_token".into(), "secret".into()),
            ("dsh_home".into(), "x".into()),
            ("NORMAL".into(), "yes".into()),
        ]);
        assert_eq!(
            env.into_iter().collect::<Vec<_>>(),
            vec![
                ("NORMAL".to_owned(), "yes".to_owned()),
                ("PATH".to_owned(), "/bin".to_owned()),
            ]
        );
    }
}
