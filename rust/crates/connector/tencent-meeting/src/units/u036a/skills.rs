//! The packaged `tencent-meeting` entry skill and the upstream guide it indexes.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::LazyLock;

/// The exact bytes of the bundled entry `SKILL.md`.
pub const ENTRY_SKILL_CONTENT: &str = include_str!("assets/skills/tencent-meeting/SKILL.md");

/// Which files of a GitHub repository an upstream skill set keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamSkillSet {
    pub repository: String,
    pub commit: String,
    pub directory: String,
    pub exclude: Vec<String>,
    pub license: String,
    pub bytes: u64,
    pub sha256: String,
}

/// The official tmeet guide at the release the plugin installs.
pub static TMEET_SKILLS: LazyLock<UpstreamSkillSet> = LazyLock::new(|| UpstreamSkillSet {
    repository: "TencentCloud/tencentmeeting-cli".into(),
    commit: "e631b355da2b001d24b82f453b65d96f39c59865".into(),
    directory: "skills/tmeet-skill".into(),
    exclude: vec!["skills/tmeet-skill/scripts/agent_init.py".into()],
    license: "LICENSE".into(),
    bytes: 181_429,
    sha256: "9bbdf81af17a49e1610063acd2a29f274313411e64a91e028588e3feb55bb7db".into(),
});

/// Return the pinned upstream skill set as owned registration data.
pub fn tmeet_skills() -> UpstreamSkillSet {
    TMEET_SKILLS.clone()
}

/// Absolute path of the packaged entry `SKILL.md` in this native crate.
pub fn entry_skill_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("units")
        .join("u036a")
        .join("assets")
        .join("skills")
        .join("tencent-meeting")
        .join("SKILL.md")
}

/// The entry body after YAML frontmatter, matching the skill content consumers render.
pub fn entry_skill_body() -> &'static str {
    let without_start = ENTRY_SKILL_CONTENT
        .strip_prefix("---\n")
        .unwrap_or(ENTRY_SKILL_CONTENT);
    let Some(end) = without_start.find("\n---\n") else {
        return without_start.trim();
    };
    without_start[end + "\n---\n".len()..].trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_is_the_exact_packaged_document() {
        assert!(entry_skill_path().is_file());
        assert!(ENTRY_SKILL_CONTENT.starts_with("---\nname: tencent-meeting\n"));
        assert!(entry_skill_body().contains("`tmeet` 由腾讯会议插件安装"));
        assert!(entry_skill_body().contains("跳过运行 `scripts/agent_init.py` 的要求"));
        assert_eq!(entry_skill_body().matches("- `tmeet-skill`：").count(), 1);
    }

    #[test]
    fn upstream_pin_is_exact() {
        let set = tmeet_skills();
        assert_eq!(set.repository, "TencentCloud/tencentmeeting-cli");
        assert_eq!(set.commit, "e631b355da2b001d24b82f453b65d96f39c59865");
        assert_eq!(set.directory, "skills/tmeet-skill");
        assert_eq!(set.exclude, ["skills/tmeet-skill/scripts/agent_init.py"]);
        assert_eq!(set.license, "LICENSE");
        assert_eq!(set.bytes, 181_429);
        assert_eq!(
            set.sha256,
            "9bbdf81af17a49e1610063acd2a29f274313411e64a91e028588e3feb55bb7db"
        );
    }
}
