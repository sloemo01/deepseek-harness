//! Pinned upstream skill archive verification, download, publication, and
//! registration.
//!
//! This unit ports `packages/connector/upstream-skills` (`archive.ts`,
//! `types.ts`, and `index.ts`). The archive/digest/path helpers were already
//! present in shallow form; this implementation preserves their public names
//! while adding the missing strict tar reader, HTTP source fallback, service
//! lifecycle, pin pruning, and entry-frontmatter behavior.

pub mod archive;
pub mod service;

pub use archive::{
    DownloadSkillSetFailure, archive_url, digest_files, download_skill_set,
    download_skill_set_detailed, fetch_archive, fetch_archive_with_client, is_kept, read_archive,
    validate_archive_path, verify_files, write_files,
};
pub use service::{
    Config, EntryMetadata, MAX_TIMER_DELAY_MS, NoopUpstreamSkillsLogger, PIN_PREFIX, PartialConfig,
    UpstreamProfileContext, UpstreamProviderControl, UpstreamProviderRegistrar,
    UpstreamSkillProvider, UpstreamSkills, UpstreamSkillsHandle, UpstreamSkillsLogger,
    WatchDisposer, read_entry, resolve_config, resolve_node_path, skills_url,
};

use serde::{Deserialize, Serialize};

/// Which files of a GitHub repository an upstream skill set keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamSkillSelection {
    /// `<owner>/<repository>` on GitHub.
    pub repository: String,
    /// The full commit id whose archive holds the files.
    pub commit: String,
    /// The kept directory relative to the repository root, without a trailing slash.
    pub directory: String,
    /// The license file kept beside the directory, relative to the repository root.
    pub license: String,
    /// Files under `directory` that are not kept, relative to the repository root.
    #[serde(default)]
    pub exclude: Vec<String>,
}

/// A selection pinned by the total size and digest of its kept files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamSkillSet {
    #[serde(flatten)]
    pub selection: UpstreamSkillSelection,
    /// Total bytes of the kept files; archive reading stops once they exceed it.
    pub bytes: u64,
    /// Lowercase hexadecimal SHA-256 digest of sorted paths and contents.
    pub sha256: String,
}

/// Where an entry skill's upstream files stand: in place, being downloaded,
/// or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpstreamSkillsState {
    Installed,
    Downloading,
    Failed,
}

/// One plugin's packaged entry skill and the upstream files it indexes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamSkillsRegistration {
    /// The skill provider's name, also the cache directory receiving the download.
    pub name: String,
    /// Absolute path of the packaged entry `SKILL.md`.
    pub entry: String,
    /// The pinned upstream files.
    pub set: UpstreamSkillSet,
    /// Configured directory holding the kept files; when set, nothing is downloaded.
    #[serde(rename = "skillsDir", default, skip_serializing_if = "Option::is_none")]
    pub skills_dir: Option<String>,
}

#[cfg(test)]
fn test_set() -> UpstreamSkillSet {
    UpstreamSkillSet {
        selection: UpstreamSkillSelection {
            repository: "vendor/skills-repo".into(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            directory: "skills".into(),
            license: "LICENSE".into(),
            exclude: vec![],
        },
        bytes: 1_000_000,
        sha256: "0".repeat(64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_paths_rejected() {
        assert!(validate_archive_path("a/../b").is_err());
        assert!(validate_archive_path("a/b").is_ok())
    }

    #[test]
    fn selection_and_state_wire_shapes_remain_camel_case_or_oracle_strings() {
        let registration = UpstreamSkillsRegistration {
            name: "vendor".into(),
            entry: "/tmp/SKILL.md".into(),
            set: test_set(),
            skills_dir: Some("/tmp/skills".into()),
        };
        let value = serde_json::to_value(&registration).unwrap();
        assert!(value.get("skillsDir").is_some());
        assert_eq!(
            serde_json::to_string(&UpstreamSkillsState::Downloading).unwrap(),
            "\"downloading\""
        );
        assert_eq!(value["set"]["repository"], "vendor/skills-repo");
    }
}
