//! Local filesystem skill provider: discovers directory-bundle and flat
//! Markdown skills from project, custom, and user roots, parses YAML
//! frontmatter, and loads bodies.
//!
//! Rust port of `packages/skill/skill-filesystem/src/index.ts`.
//!
//! Cross-lane facades: the registry contract mirrors `dsh-skill-skill`
//! (`u031c`); host watching belongs to the integration layer, which forwards
//! mutations into [`observe_host_mutation`] semantics.

use dsh_prelude::tokio;
use std::path::{Path, PathBuf};

pub const PROJECT_DSH_RANK: i64 = 100;
pub const PROJECT_AGENTS_RANK: i64 = 200;
pub const CUSTOM_RANK: i64 = 300;
pub const USER_DSH_RANK: i64 = 400;
pub const USER_AGENTS_RANK: i64 = 500;
pub const BUNDLED_SKILL_RANK: i64 = 500;
pub const DEFAULT_WATCH_STABILITY_THRESHOLD_MS: u64 = 200;
pub const DEFAULT_WATCH_POLL_INTERVAL_MS: u64 = 100;
pub const DEFAULT_WATCH_MAX_PROJECTS: u64 = 128;

/// Cordis plugin identity.
pub const NAME: &str = "skill-filesystem";

/// Local filesystem skill provider configuration.
#[derive(Debug, Clone)]
pub struct SkillFilesystemConfig {
    pub provider_name: String,
    pub include_default_roots: bool,
    pub dsh_home: Option<PathBuf>,
    pub agents_home: Option<PathBuf>,
    pub custom_skill_dirs: Vec<PathBuf>,
    pub watch: bool,
    pub watch_use_polling: bool,
    pub watch_stability_threshold_ms: u64,
    pub watch_poll_interval_ms: u64,
    pub watch_max_projects: u64,
    pub watch_follow_symlinks: bool,
    pub bundled_skill_dir: Option<PathBuf>,
}

impl Default for SkillFilesystemConfig {
    fn default() -> Self {
        Self {
            provider_name: "filesystem".to_string(),
            include_default_roots: true,
            dsh_home: None,
            agents_home: None,
            custom_skill_dirs: Vec::new(),
            watch: true,
            watch_use_polling: false,
            watch_stability_threshold_ms: DEFAULT_WATCH_STABILITY_THRESHOLD_MS,
            watch_poll_interval_ms: DEFAULT_WATCH_POLL_INTERVAL_MS,
            watch_max_projects: DEFAULT_WATCH_MAX_PROJECTS,
            watch_follow_symlinks: true,
            bundled_skill_dir: None,
        }
    }
}

impl SkillFilesystemConfig {
    pub fn validate(&self) -> Result<(), String> {
        for (field, value) in [
            (
                "watchStabilityThresholdMs",
                self.watch_stability_threshold_ms,
            ),
            ("watchPollIntervalMs", self.watch_poll_interval_ms),
            ("watchMaxProjects", self.watch_max_projects),
        ] {
            if value < 1 {
                return Err(format!(
                    "skill-filesystem: {field} must be a positive integer"
                ));
            }
        }
        if self.provider_name.is_empty() {
            return Err("skill-filesystem: providerName must be non-empty".to_string());
        }
        Ok(())
    }
}

/// One configured root in rank order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRoot {
    pub path: PathBuf,
    pub source: String,
    pub rank: i64,
    pub skip_system: bool,
    pub project_root: Option<PathBuf>,
    pub trusted_host: bool,
}

/// Compute the root layout exactly as the provider does: project roots from
/// `cwd`, then custom, then user roots, then bundled.
pub fn root_layout(
    config: &SkillFilesystemConfig,
    cwd: Option<&Path>,
    project_root: Option<&Path>,
    dsh_home: &Path,
    agents_home: &Path,
    env_bundled: Option<PathBuf>,
) -> Vec<SkillRoot> {
    let mut roots = Vec::new();
    if config.include_default_roots && cwd.is_some() {
        if let Some(project) = project_root {
            roots.push(SkillRoot {
                path: project.join(".dsh/skills"),
                source: "project-dsh".to_string(),
                rank: PROJECT_DSH_RANK,
                skip_system: false,
                project_root: Some(project.to_path_buf()),
                trusted_host: false,
            });
            roots.push(SkillRoot {
                path: project.join(".agents/skills"),
                source: "project-agents".to_string(),
                rank: PROJECT_AGENTS_RANK,
                skip_system: false,
                project_root: Some(project.to_path_buf()),
                trusted_host: false,
            });
        }
    }
    for path in &config.custom_skill_dirs {
        roots.push(SkillRoot {
            path: path.clone(),
            source: "custom".to_string(),
            rank: CUSTOM_RANK,
            skip_system: false,
            project_root: None,
            trusted_host: false,
        });
    }
    if config.include_default_roots {
        roots.push(SkillRoot {
            path: dsh_home.join("skills"),
            source: "user-dsh".to_string(),
            rank: USER_DSH_RANK,
            skip_system: true,
            project_root: None,
            trusted_host: false,
        });
        roots.push(SkillRoot {
            path: agents_home.join("skills"),
            source: "user-agents".to_string(),
            rank: USER_AGENTS_RANK,
            skip_system: false,
            project_root: None,
            trusted_host: false,
        });
    }
    // The environment bundled root is a default root: an isolated provider
    // sees only its explicit roots.
    let bundled = config
        .bundled_skill_dir
        .clone()
        .or(if config.include_default_roots {
            env_bundled
        } else {
            None
        });
    if let Some(path) = bundled {
        roots.push(SkillRoot {
            path,
            source: "bundled".to_string(),
            rank: BUNDLED_SKILL_RANK,
            skip_system: false,
            project_root: None,
            trusted_host: true,
        });
    }
    roots
}

/// The skill-name grammar shared with `dsh-skill`.
pub fn is_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && !name.ends_with('-')
        && name.split('-').all(|part| !part.is_empty())
}

/// Parse the `---` YAML frontmatter block. Returns `(yaml_text, body)`.
pub fn parse_frontmatter(raw: &str) -> Option<(String, String)> {
    let first_newline = raw.find('\n')?;
    let first_line = raw[..first_newline].trim_end_matches('\r');
    if first_line != "---" {
        return None;
    }
    let start = first_newline + 1;
    let mut line_start = start;
    loop {
        if line_start > raw.len() {
            return None;
        }
        let next_newline = raw[line_start..].find('\n').map(|i| i + line_start);
        let line_end = next_newline.unwrap_or(raw.len());
        let line = raw[line_start..line_end].trim_end_matches('\r');
        if line == "---" {
            let body_start = next_newline.map_or(raw.len(), |i| i + 1);
            return Some((
                raw[start..line_start].to_string(),
                raw[body_start..].to_string(),
            ));
        }
        match next_newline {
            None => return None,
            Some(i) => line_start = i + 1,
        }
    }
}

/// Minimal YAML-field extraction for the scalar keys skills use (the full
/// YAML parser belongs to the integration layer's yaml crate; this covers
/// the simple `key: value` and boolean scalar shapes the format uses).
pub fn frontmatter_field<'a>(yaml: &'a str, key: &str) -> Option<&'a str> {
    for line in yaml.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            if let Some(value) = rest.strip_prefix(':') {
                let value = value.trim();
                if !value.is_empty() {
                    return Some(value);
                }
            }
        }
    }
    None
}

pub fn frontmatter_boolean(yaml: &str, key: &str) -> Option<bool> {
    frontmatter_field(yaml, key).map(|value| value == "true")
}

/// Invocation policy parsed from frontmatter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FsInvocationPolicy {
    pub model_invocable: bool,
    pub user_invocable: bool,
}

/// Reject legacy keys loudly, then derive the policy.
pub fn parse_invocation_policy(yaml: &str) -> Result<FsInvocationPolicy, String> {
    for (legacy, current) in [
        ("disableModelInvocation", "disable-model-invocation"),
        ("modelInvocable", "disable-model-invocation"),
        ("userInvocable", "user-invocable"),
    ] {
        if frontmatter_field(yaml, legacy).is_some() {
            return Err(format!(
                "legacy frontmatter key {legacy:?} is no longer supported; use {current:?}"
            ));
        }
    }
    let disable_model = frontmatter_boolean(yaml, "disable-model-invocation");
    let user_invocable = frontmatter_boolean(yaml, "user-invocable");
    Ok(FsInvocationPolicy {
        model_invocable: disable_model != Some(true),
        user_invocable: user_invocable != Some(false),
    })
}

/// One parsed skill file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSkill {
    pub name: String,
    pub description: String,
    pub when_to_use: Option<String>,
    pub invocation: FsInvocationPolicy,
    pub path: String,
    pub content: String,
}

/// Parse failure categories rendered as warnings; the file is omitted from
/// the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillParseFailure {
    MissingFrontmatter,
    InvalidYaml,
    MissingNameOrDescription,
    InvalidName(String),
    InvalidInvocation(String),
}

/// Parse one skill file's raw text.
pub fn parse_skill_text(path: &str, content: &str) -> Result<ParsedSkill, SkillParseFailure> {
    let Some((yaml, body)) = parse_frontmatter(content) else {
        return Err(SkillParseFailure::MissingFrontmatter);
    };
    let name = frontmatter_field(&yaml, "name");
    let description = frontmatter_field(&yaml, "description");
    let (Some(name), Some(description)) = (name, description) else {
        return Err(SkillParseFailure::MissingNameOrDescription);
    };
    if !is_skill_name(name) {
        return Err(SkillParseFailure::InvalidName(name.to_string()));
    }
    let invocation =
        parse_invocation_policy(&yaml).map_err(SkillParseFailure::InvalidInvocation)?;
    Ok(ParsedSkill {
        name: name.to_string(),
        description: description.to_string(),
        when_to_use: frontmatter_field(&yaml, "whenToUse").map(str::to_string),
        invocation,
        path: path.to_string(),
        content: body.trim().to_string(),
    })
}

/// Root entry kinds discovered in one scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillEntryKind {
    Directory,
    MarkdownFile,
    Other,
}

/// Classify one root entry into its locator shape: directory bundles use
/// `<entry>/SKILL.md` with the entry as resource base; flat `*.md` files use
/// themselves with the root as resource base.
pub fn entry_locator(
    root: &Path,
    entry_name: &str,
    kind: &SkillEntryKind,
) -> Option<(PathBuf, PathBuf)> {
    match kind {
        SkillEntryKind::Directory => {
            let directory = root.join(entry_name);
            Some((directory.join("SKILL.md"), directory))
        }
        SkillEntryKind::MarkdownFile if entry_name.ends_with(".md") => {
            Some((root.join(entry_name), root.to_path_buf()))
        }
        _ => None,
    }
}

/// Whether a watch event path is relevant to this root's catalog.
pub fn is_relevant_watch_path(
    root: &SkillRoot,
    path: &Path,
    segments_override: Option<Vec<String>>,
) -> bool {
    let segments = segments_override.or_else(|| contained_segments(&root.path, path));
    let Some(segments) = segments else {
        return false;
    };
    if segments.is_empty() {
        return true;
    }
    if root.skip_system && segments[0] == ".system" {
        return false;
    }
    if segments.len() == 1 {
        return segments[0].ends_with(".md");
    }
    segments.len() == 2 && segments[1] == "SKILL.md"
}

/// Whether a path could hold a skill under this root.
pub fn is_potential_skill_path(root: &SkillRoot, path: &Path) -> bool {
    let Some(segments) = contained_segments(&root.path, path) else {
        return false;
    };
    if segments.is_empty() || segments.len() > 2 {
        return false;
    }
    if root.skip_system && segments[0] == ".system" {
        return false;
    }
    if segments.len() == 1 {
        segments[0].ends_with(".md")
    } else {
        segments[1] == "SKILL.md"
    }
}

/// Path segments of `path` relative to `root`, or `None` when uncontained.
pub fn contained_segments(root: &Path, path: &Path) -> Option<Vec<String>> {
    let relative = path.strip_prefix(root).ok()?;
    if relative.as_os_str().is_empty() {
        return Some(Vec::new());
    }
    Some(
        relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy().to_string())
            .collect(),
    )
}

/// Discover every parseable skill under one root, sorted by entry name.
pub async fn discover_root(root: &SkillRoot) -> Vec<(ParsedSkill, PathBuf)> {
    let mut entries: Vec<(String, SkillEntryKind)> = Vec::new();
    let Ok(mut read) = tokio::fs::read_dir(&root.path).await else {
        return Vec::new();
    };
    while let Ok(Some(entry)) = read.next_entry().await {
        let name = entry.file_name().to_string_lossy().to_string();
        if root.skip_system && name == ".system" {
            continue;
        }
        let kind = match entry.file_type().await {
            Ok(file_type) if file_type.is_dir() => SkillEntryKind::Directory,
            Ok(file_type) if file_type.is_file() => {
                if name.ends_with(".md") {
                    SkillEntryKind::MarkdownFile
                } else {
                    SkillEntryKind::Other
                }
            }
            Ok(file_type) if file_type.is_symlink() => {
                match tokio::fs::metadata(entry.path()).await {
                    Ok(meta) if meta.is_dir() => SkillEntryKind::Directory,
                    Ok(meta) if meta.is_file() && name.ends_with(".md") => {
                        SkillEntryKind::MarkdownFile
                    }
                    _ => SkillEntryKind::Other,
                }
            }
            _ => SkillEntryKind::Other,
        };
        entries.push((name, kind));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let mut skills = Vec::new();
    for (name, kind) in entries {
        let Some((locator, base)) = entry_locator(&root.path, &name, &kind) else {
            continue;
        };
        let Ok(content) = tokio::fs::read_to_string(&locator).await else {
            continue;
        };
        let display = locator.display().to_string();
        if let Ok(parsed) = parse_skill_text(&display, &content) {
            skills.push((parsed, base));
        }
    }
    skills
}

/// First-party mutation observation: `edit`/`write` tool actors invalidate.
pub fn mutation_tool_name(actor_name: Option<&str>) -> bool {
    matches!(actor_name, Some("edit") | Some("write"))
}

/// Watch invalidation is synchronous after a first-party mutation.
pub fn observe_host_mutation(root: &SkillRoot, path: &Path) -> bool {
    is_potential_skill_path(root, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_parsing() {
        let raw = "---\nname: office\ndescription: Office workflows\nwhenToUse: docs\n---\n\n# Body\nText.\n";
        let parsed = parse_skill_text("/x/office/SKILL.md", raw).expect("parsed");
        assert_eq!(parsed.name, "office");
        assert_eq!(parsed.description, "Office workflows");
        assert_eq!(parsed.when_to_use.as_deref(), Some("docs"));
        assert_eq!(parsed.content, "# Body\nText.");
        assert!(parsed.invocation.model_invocable);
        assert!(parsed.invocation.user_invocable);
        assert!(parse_skill_text("/x", "no frontmatter").is_err());
    }

    #[test]
    fn invocation_policy_flags() {
        let yaml = "disable-model-invocation: true\nuser-invocable: false\n";
        let policy = parse_invocation_policy(yaml).expect("policy");
        assert!(!policy.model_invocable);
        assert!(!policy.user_invocable);
        assert!(parse_invocation_policy("modelInvocable: true\n").is_err());
    }

    #[test]
    fn skill_name_grammar() {
        assert!(is_skill_name("office"));
        assert!(is_skill_name("my-skill-2"));
        assert!(!is_skill_name(""));
        assert!(!is_skill_name("-bad"));
        assert!(!is_skill_name("bad-"));
        assert!(!is_skill_name("Bad"));
        assert!(!is_skill_name("a--b"));
    }

    #[test]
    fn root_layout_ranks() {
        let config = SkillFilesystemConfig::default();
        let roots = root_layout(
            &config,
            Some(Path::new("/work")),
            Some(Path::new("/work")),
            Path::new("/home/.dsh"),
            Path::new("/home/.agents"),
            None,
        );
        assert_eq!(roots.len(), 4);
        assert_eq!(roots[0].rank, PROJECT_DSH_RANK);
        assert_eq!(roots[1].rank, PROJECT_AGENTS_RANK);
        assert_eq!(roots[2].rank, USER_DSH_RANK);
        assert!(roots[2].skip_system);
        assert_eq!(roots[3].rank, USER_AGENTS_RANK);
    }

    #[test]
    fn watch_path_relevance() {
        let root = SkillRoot {
            path: PathBuf::from("/root"),
            source: "custom".to_string(),
            rank: 300,
            skip_system: true,
            project_root: None,
            trusted_host: false,
        };
        assert!(is_potential_skill_path(
            &root,
            Path::new("/root/office/SKILL.md")
        ));
        assert!(is_potential_skill_path(&root, Path::new("/root/flat.md")));
        assert!(!is_potential_skill_path(
            &root,
            Path::new("/root/.system/x/SKILL.md")
        ));
        assert!(!is_potential_skill_path(&root, Path::new("/outside/x.md")));
    }
}
