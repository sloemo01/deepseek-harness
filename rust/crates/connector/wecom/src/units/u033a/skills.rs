//! The packaged `wecom` entry skill and the upstream guides it indexes.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Which files of a GitHub repository an upstream skill set keeps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamSkillSelection {
    /// `<owner>/<repository>` on GitHub.
    pub repository: String,
    /// The full commit id whose archive holds the files.
    pub commit: String,
    /// The kept directory relative to the repository root.
    pub directory: String,
    /// Files under `directory` that are not kept, relative to the repository root.
    pub exclude: Vec<String>,
    /// The license file kept beside the directory.
    pub license: String,
}

/// A selection pinned by the total size and digest of its kept files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamSkillSet {
    #[serde(flatten)]
    pub selection: UpstreamSkillSelection,
    /// Total bytes of the kept files.
    pub bytes: u64,
    /// Lowercase hexadecimal SHA-256 digest of the kept files' sorted paths and contents.
    pub sha256: String,
}

fn build_wecom_skills() -> UpstreamSkillSet {
    UpstreamSkillSet {
        selection: UpstreamSkillSelection {
            repository: "WecomTeam/wecom-cli".to_owned(),
            commit: "4c74ff28838d8fba267eaab5179d9d56f9ca61ae".to_owned(),
            directory: "skills".to_owned(),
            exclude: Vec::new(),
            license: "LICENSE".to_owned(),
        },
        bytes: 1_754_686,
        sha256: "c75045cc5297d5886c8a7ff01c993a782e50cbd4aa6f6559394b695157d52e10".to_owned(),
    }
}

/// Every skill of the official WeCom CLI repository, at the commit the entry's
/// index and guidance were verified with.
pub static WECOM_SKILLS: LazyLock<UpstreamSkillSet> = LazyLock::new(build_wecom_skills);

/// Owned copy of the pinned upstream descriptor.
pub fn wecom_skills() -> UpstreamSkillSet {
    WECOM_SKILLS.clone()
}

/// Constant form of the pinned upstream descriptor for registration data that
/// does not need owned strings.
pub const WECOM_SKILLS_REPOSITORY: &str = "WecomTeam/wecom-cli";
pub const WECOM_SKILLS_COMMIT: &str = "4c74ff28838d8fba267eaab5179d9d56f9ca61ae";
pub const WECOM_SKILLS_DIRECTORY: &str = "skills";
pub const WECOM_SKILLS_LICENSE: &str = "LICENSE";
pub const WECOM_SKILLS_BYTES: u64 = 1_754_686;
pub const WECOM_SKILLS_SHA256: &str =
    "c75045cc5297d5886c8a7ff01c993a782e50cbd4aa6f6559394b695157d52e10";

/// Exact content of the packaged entry `SKILL.md`. Native packaging can
/// materialize this asset when it does not ship the npm file tree verbatim.
pub const ENTRY_SKILL_CONTENT: &str = include_str!("assets/skills/wecom/SKILL.md");

/// The packaged entry path below the plugin package root. Native packaging
/// passes that root explicitly rather than relying on TypeScript `import.meta`.
pub fn entry_path(package_root: &Path) -> PathBuf {
    package_root.join("skills").join("wecom").join("SKILL.md")
}

/// The body the `skill` tool returns: the file without its YAML frontmatter.
pub fn entry_skill_body() -> &'static str {
    let text = ENTRY_SKILL_CONTENT;
    let relative_end = text[4..]
        .find("\n---\n")
        .expect("entry skill frontmatter end");
    let end = 4 + relative_end;
    &text[end + "\n---\n".len()..]
}

/// Guide names indexed by the entry, in document order.
pub fn indexed_guides() -> Vec<&'static str> {
    entry_skill_body()
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("- `")?;
            let end = rest.find("`：")?;
            let name = &rest[..end];
            (name.len() > "wecomcli-".len()
                && name.starts_with("wecomcli-")
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'-'))
            .then_some(name)
        })
        .collect()
}

/// The `skills/<guide>/SKILL.md` directories of the pinned commit.
pub const PINNED_GUIDES: &[&str] = &[
    "wecomcli-calendar",
    "wecomcli-contact",
    "wecomcli-disk",
    "wecomcli-doc",
    "wecomcli-doc-manage",
    "wecomcli-email",
    "wecomcli-media",
    "wecomcli-meeting",
    "wecomcli-message",
    "wecomcli-pptx",
    "wecomcli-shared",
    "wecomcli-sheet",
    "wecomcli-smartpage",
    "wecomcli-smartsheet",
    "wecomcli-todo",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_the_verified_upstream_archive() {
        let set = wecom_skills();
        assert_eq!(set.selection.repository, WECOM_SKILLS_REPOSITORY);
        assert_eq!(set.selection.commit, WECOM_SKILLS_COMMIT);
        assert_eq!(set.selection.directory, WECOM_SKILLS_DIRECTORY);
        assert!(set.selection.exclude.is_empty());
        assert_eq!(set.selection.license, WECOM_SKILLS_LICENSE);
        assert_eq!(set.bytes, WECOM_SKILLS_BYTES);
        assert_eq!(set.sha256, WECOM_SKILLS_SHA256);
    }

    #[test]
    fn entry_is_the_packaged_wecom_skill() {
        assert_eq!(
            entry_path(Path::new("/plugin")),
            Path::new("/plugin/skills/wecom/SKILL.md")
        );
    }

    #[test]
    fn entry_indexes_every_pinned_guide_once_below_the_pruner_threshold() {
        let mut indexed = indexed_guides();
        indexed.sort_unstable();
        let mut pinned = PINNED_GUIDES.to_vec();
        pinned.sort_unstable();
        assert_eq!(indexed, pinned);
        assert!(entry_skill_body().chars().count() < 8_192);
        assert!(entry_skill_body().contains("`wecom-cli` 由企业微信插件安装"));
        assert!(!entry_skill_body().starts_with("---"));
    }
}
