//! Instruction-file discovery and bounded, abort-aware reads.
//!
//! Ported from `packages/context/agent-instructions/src/files.ts`. The oracle
//! dispatches each probe between the host filesystem and a `ctx.fs` provider;
//! this port abstracts that dispatch behind [`InstructionIo`] and ships the
//! host implementation with exact node-fallback semantics.

use std::io::Read;

use dsh_prelude::async_trait;

use crate::units::u028b::config::{
    Config, DiscoveryOptions, ResolvedConfig, ResolvedDiscoveryConfig, resolve_config,
    resolve_discovery_config,
};
use crate::units::u028b::digest::trimmed_instruction_digest;
use crate::units::u028b::nodepath;
use crate::units::u028b::paths::{agents_home_display, dsh_home_display};
use crate::units::u028b::render::{
    RenderOptions, USER_GLOBAL_DIRECTORIES, USER_GLOBAL_DIRECTORY, USER_GLOBAL_FILE,
    decode_scope_key, escape_project_display_path, instruction_candidate_group,
    render_agent_instruction_set, scope_for_display_path,
};
use crate::units::u028b::types::{
    FsVersion, InstructionFile, LoadedInstructionFile, ProbedInstructionFile,
    RenderedAgentInstructions,
};

/// Tri-state file probe that distinguishes confirmed absence from provider failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatProbe {
    Present {
        size: Option<u64>,
        version: Option<FsVersion>,
    },
    Absent,
    Unavailable,
}

/// The probe/read surface the oracle's `FileSystem` provider and node fallback share.
#[async_trait]
pub trait InstructionIo {
    /// Classify one candidate path: present regular file, confirmed absence, or failure.
    async fn stat_file(&self, path: &str) -> StatProbe;
    /// Stream the full UTF-8 text of one present file, or `None` when it disappears mid-read.
    async fn read_text(&self, path: &str) -> Option<String>;
    /// Whether a project-root marker exists; errors propagate unlike file probes.
    async fn marker_exists(&self, path: &str) -> Result<bool, std::io::Error>;
}

/// Host filesystem implementation with node-fallback semantics: no freshness
/// versions, `stat` follows final-component symlinks, missing paths are absent.
pub struct HostInstructionIo;

#[async_trait]
impl InstructionIo for HostInstructionIo {
    async fn stat_file(&self, path: &str) -> StatProbe {
        match std::fs::metadata(path) {
            Ok(metadata) => {
                if !metadata.is_file() {
                    return StatProbe::Absent;
                }
                StatProbe::Present {
                    size: Some(metadata.len()),
                    version: None,
                }
            }
            Err(error) => match error.kind() {
                std::io::ErrorKind::NotFound => StatProbe::Absent,
                _ => {
                    if error.raw_os_error() == Some(20) {
                        // ENOTDIR is confirmed absence, like the oracle.
                        StatProbe::Absent
                    } else {
                        StatProbe::Unavailable
                    }
                }
            },
        }
    }

    async fn read_text(&self, path: &str) -> Option<String> {
        read_host_text(path)
    }

    async fn marker_exists(&self, path: &str) -> Result<bool, std::io::Error> {
        match std::fs::metadata(path) {
            Ok(_) => Ok(true),
            Err(error) => match error.kind() {
                std::io::ErrorKind::NotFound => Ok(false),
                _ => {
                    if error.raw_os_error() == Some(20) {
                        Ok(false)
                    } else {
                        Err(error)
                    }
                }
            },
        }
    }
}

fn read_host_text(path: &str) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}

/// Directory entries that identify the project root while walking upward from cwd.
///
/// Walk upward to the first directory containing a configured root marker.
pub async fn find_project_root(
    cwd: &str,
    markers: &[String],
    io: &dyn InstructionIo,
) -> Result<String, std::io::Error> {
    let mut current = nodepath::resolve(&[cwd]);
    loop {
        for marker in markers {
            let candidate = nodepath::join(&[&current, marker]);
            if io.marker_exists(&candidate).await? {
                return Ok(current);
            }
        }
        let parent = nodepath::dirname(&current);
        if parent == current {
            return Ok(nodepath::resolve(&[cwd]));
        }
        current = parent;
    }
}

/// Build the inclusive root-to-cwd directory chain, broadest first.
pub fn ancestor_chain(root: &str, cwd: &str) -> Vec<String> {
    let mut chain = Vec::new();
    let mut current = nodepath::resolve(&[cwd]);
    let resolved_root = nodepath::resolve(&[root]);
    while current != resolved_root {
        chain.push(current.clone());
        let parent = nodepath::dirname(&current);
        if parent == current {
            break;
        }
        current = parent;
    }
    chain.push(resolved_root);
    chain.reverse();
    chain
}

/// Find descendant directories crossed between a cwd and a touched file.
pub fn descendant_dirs_between(root: &str, touched_path: &str) -> Vec<String> {
    let resolved_root = nodepath::resolve(&[root]);
    let target_path = if nodepath::is_absolute(touched_path) {
        nodepath::resolve(&[touched_path])
    } else {
        nodepath::resolve(&[&resolved_root, touched_path])
    };
    let target_dir = nodepath::dirname(&target_path);
    let rel = nodepath::relative(&resolved_root, &target_dir);
    if rel.is_empty() || rel.starts_with("..") || nodepath::is_absolute(&rel) {
        return Vec::new();
    }
    ancestor_chain(&resolved_root, &target_dir)
        .into_iter()
        .skip(1)
        .collect()
}

/// Convert an absolute instruction path to its project display path.
pub fn relative_display(root: &str, path: &str) -> String {
    escape_project_display_path(&nodepath::relative(root, path))
}

struct UserGlobalRoot {
    directory: &'static str,
    home: String,
    display: String,
}

fn user_global_roots(config: &ResolvedDiscoveryConfig) -> Vec<UserGlobalRoot> {
    USER_GLOBAL_DIRECTORIES
        .iter()
        .map(|directory| match *directory {
            USER_GLOBAL_DIRECTORY => UserGlobalRoot {
                directory,
                home: config.dsh_home.clone(),
                display: dsh_home_display(&config.dsh_home),
            },
            _ => UserGlobalRoot {
                directory,
                home: config.agents_home.clone(),
                display: agents_home_display(&config.agents_home),
            },
        })
        .collect()
}

struct DiscoveredInstructionFile {
    absolute_path: String,
    display_path: String,
    size: Option<u64>,
    version: Option<FsVersion>,
}

/// Discovery inputs shared by baseline loading and reconciliation.
#[derive(Debug, Clone, Default)]
pub struct DiscoverOptions {
    pub cwd: String,
    pub dsh_home: Option<String>,
    pub agents_home: Option<String>,
    pub project_root_markers: Option<Vec<String>>,
    pub instruction_file_candidates: Option<Vec<String>>,
    pub local_instruction_file_candidates: Option<Vec<String>>,
    pub project_root: Option<String>,
}

impl DiscoverOptions {
    fn discovery_options(&self) -> DiscoveryOptions {
        DiscoveryOptions {
            project_root_markers: self.project_root_markers.clone(),
            instruction_file_candidates: self.instruction_file_candidates.clone(),
            local_instruction_file_candidates: self.local_instruction_file_candidates.clone(),
            dsh_home: self.dsh_home.clone(),
            agents_home: self.agents_home.clone(),
        }
    }
}

/// Baseline loading inputs: discovery plus byte budgets and replacement intent.
#[derive(Debug, Clone, Default)]
pub struct LoadOptions {
    pub discover: DiscoverOptions,
    pub max_bytes: f64,
    pub max_source_bytes: Option<f64>,
    pub replace_previous_baseline: Option<bool>,
}

async fn all_existing_instruction_files(
    dir: &str,
    root: &str,
    candidates: &[String],
    io: &dyn InstructionIo,
) -> Vec<DiscoveredInstructionFile> {
    let mut found = Vec::new();
    for candidate in candidates {
        let path = nodepath::join(&[dir, candidate]);
        if let StatProbe::Present { size, version } = io.stat_file(&path).await {
            found.push(DiscoveredInstructionFile {
                absolute_path: path.clone(),
                display_path: relative_display(root, &path),
                size,
                version,
            });
        }
    }
    found
}

async fn discover_instruction_files(
    options: &DiscoverOptions,
    io: &dyn InstructionIo,
) -> Result<Vec<DiscoveredInstructionFile>, std::io::Error> {
    let config = resolve_discovery_config(&options.discovery_options());
    let mut files: Vec<DiscoveredInstructionFile> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add_file = |file: DiscoveredInstructionFile| {
        if seen.insert(file.absolute_path.clone()) {
            files.push(file);
        }
    };

    for root in user_global_roots(&config) {
        let absolute_path = nodepath::join(&[&root.home, USER_GLOBAL_FILE]);
        if let StatProbe::Present { size, version } = io.stat_file(&absolute_path).await {
            add_file(DiscoveredInstructionFile {
                absolute_path: absolute_path.clone(),
                display_path: format!("{}/{USER_GLOBAL_FILE}", root.display),
                size,
                version,
            });
        }
    }

    let cwd = nodepath::resolve(&[&options.cwd]);
    let project_root = match &options.project_root {
        Some(root) => root.clone(),
        None => find_project_root(&cwd, &config.project_root_markers, io).await?,
    };
    for dir in ancestor_chain(&project_root, &cwd) {
        for candidates in [
            &config.instruction_file_candidates,
            &config.local_instruction_file_candidates,
        ] {
            for file in all_existing_instruction_files(&dir, &project_root, candidates, io).await {
                add_file(file);
            }
        }
    }
    Ok(files)
}

/// Discover host-visible user-global and root-to-cwd instruction candidates.
pub async fn discover_baseline_instruction_files(
    options: &DiscoverOptions,
    io: &dyn InstructionIo,
) -> Result<Vec<InstructionFile>, std::io::Error> {
    Ok(discover_instruction_files(options, io)
        .await?
        .into_iter()
        .map(|file| InstructionFile {
            absolute_path: file.absolute_path,
            display_path: file.display_path,
        })
        .collect())
}

/// Read one candidate under the per-file source cap; `None` when over budget or unreadable.
async fn read_bounded(
    absolute_path: &str,
    size: Option<u64>,
    max_source_bytes: f64,
    io: &dyn InstructionIo,
) -> Option<String> {
    if let Some(size) = size
        && (size as f64) > max_source_bytes
    {
        return None;
    }
    let content = io.read_text(absolute_path).await?;
    if (content.len() as f64) > max_source_bytes {
        return None;
    }
    Some(content)
}

/// Drop later candidates whose trimmed content duplicates an earlier candidate
/// in the same candidate group.
pub fn dedup_instruction_files_by_candidate_group(
    files: &[LoadedInstructionFile],
) -> Vec<LoadedInstructionFile> {
    let mut kept_digests_by_group: std::collections::HashMap<
        String,
        std::collections::HashSet<String>,
    > = std::collections::HashMap::new();
    let mut kept = Vec::new();
    for file in files {
        let group = instruction_candidate_group(&scope_for_display_path(&file.display_path));
        let digests = kept_digests_by_group.entry(group).or_default();
        let digest = trimmed_instruction_digest(&file.content);
        if digests.contains(&digest) {
            continue;
        }
        digests.insert(digest);
        kept.push(file.clone());
    }
    kept
}

/// Rendered baseline plus the successfully read and byte-budget-retained files.
#[derive(Debug)]
pub struct RenderedInstructionSet {
    pub rendered: RenderedAgentInstructions,
    pub observed: Vec<LoadedInstructionFile>,
    pub deduped: Vec<LoadedInstructionFile>,
    pub included: Vec<LoadedInstructionFile>,
}

/// Discover, read, and render the baseline instruction chain.
pub async fn load_baseline_instructions(
    options: &LoadOptions,
    io: &dyn InstructionIo,
) -> Result<Option<RenderedAgentInstructions>, std::io::Error> {
    Ok(load_baseline_instruction_set(options, io)
        .await?
        .map(|set| set.rendered))
}

fn config_from_load_options(options: &LoadOptions) -> ResolvedConfig {
    let mut config = resolve_config(&Config {
        project_root_markers: options.discover.project_root_markers.clone(),
        max_bytes: options.max_bytes,
        max_source_bytes: options.max_source_bytes,
        instruction_file_candidates: options.discover.instruction_file_candidates.clone(),
        local_instruction_file_candidates: options
            .discover
            .local_instruction_file_candidates
            .clone(),
    });
    if let Some(home) = &options.discover.dsh_home {
        config.discovery.dsh_home = crate::units::u028b::paths::resolve_dsh_home(Some(home));
    }
    if let Some(home) = &options.discover.agents_home {
        config.discovery.agents_home = crate::units::u028b::paths::resolve_agents_home(Some(home));
    }
    config
}

/// Load a baseline together with the files retained after rendering.
pub async fn load_baseline_instruction_set(
    options: &LoadOptions,
    io: &dyn InstructionIo,
) -> Result<Option<RenderedInstructionSet>, std::io::Error> {
    let config = config_from_load_options(options);
    if config.max_bytes <= 0.0 || !config.max_bytes.is_finite() {
        return Ok(None);
    }
    if config.max_source_bytes <= 0.0 || !config.max_source_bytes.is_finite() {
        return Ok(None);
    }
    let discovered = discover_instruction_files(&options.discover, io).await?;
    let mut loaded: Vec<LoadedInstructionFile> = Vec::new();
    for file in discovered {
        if let Some(content) =
            read_bounded(&file.absolute_path, file.size, config.max_source_bytes, io).await
        {
            loaded.push(LoadedInstructionFile {
                absolute_path: file.absolute_path,
                display_path: file.display_path,
                content,
                version: file.version,
            });
        }
    }
    let kept = dedup_instruction_files_by_candidate_group(&loaded);
    if kept.is_empty() {
        if options.replace_previous_baseline != Some(true) {
            return Ok(None);
        }
        let (rendered, included) = render_agent_instruction_set(
            &[],
            RenderOptions {
                max_bytes: config.max_bytes,
                replace_previous_baseline: Some(true),
            },
        );
        return Ok(Some(RenderedInstructionSet {
            rendered,
            observed: Vec::new(),
            deduped: Vec::new(),
            included,
        }));
    }
    let kept_paths: std::collections::HashSet<&str> = kept
        .iter()
        .map(|file| file.absolute_path.as_str())
        .collect();
    let (rendered, included) = render_agent_instruction_set(
        &kept,
        RenderOptions {
            max_bytes: config.max_bytes,
            replace_previous_baseline: options.replace_previous_baseline,
        },
    );
    Ok(Some(RenderedInstructionSet {
        rendered,
        deduped: loaded
            .iter()
            .filter(|file| !kept_paths.contains(file.absolute_path.as_str()))
            .cloned()
            .collect(),
        observed: loaded,
        included,
    }))
}

/// Resolve the file and display paths for one logical instruction candidate.
pub fn scope_instruction_file(
    scope: &str,
    project_root: &str,
    resolved: &ResolvedDiscoveryConfig,
) -> InstructionFile {
    let (directory, candidate_name) = decode_scope_key(scope);
    let global_root = user_global_roots(resolved)
        .into_iter()
        .find(|root| root.directory == directory);
    let dir = match &global_root {
        Some(root) => root.home.clone(),
        None => {
            if directory == "." {
                project_root.to_string()
            } else {
                nodepath::join(&[project_root, &directory])
            }
        }
    };
    let absolute_path = nodepath::join(&[&dir, &candidate_name]);
    InstructionFile {
        display_path: match &global_root {
            Some(root) => format!("{}/{candidate_name}", root.display),
            None => relative_display(project_root, &absolute_path),
        },
        absolute_path,
    }
}

/// Tri-state scope probe that distinguishes confirmed absence from provider failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeInstructionProbe {
    Present(ProbedInstructionFile),
    Absent,
    Unavailable,
}

/// Probe the current provider metadata for one per-candidate instruction scope.
pub async fn probe_scope_instruction(
    scope: &str,
    project_root: &str,
    resolved: &ResolvedDiscoveryConfig,
    io: &dyn InstructionIo,
) -> ScopeInstructionProbe {
    let candidate = scope_instruction_file(scope, project_root, resolved);
    match io.stat_file(&candidate.absolute_path).await {
        StatProbe::Present { size, version } => {
            ScopeInstructionProbe::Present(ProbedInstructionFile {
                absolute_path: candidate.absolute_path,
                display_path: candidate.display_path,
                version,
                size,
            })
        }
        StatProbe::Absent => ScopeInstructionProbe::Absent,
        StatProbe::Unavailable => ScopeInstructionProbe::Unavailable,
    }
}

/// Read one already-probed scope candidate under the configured source cap.
pub async fn read_scope_instruction(
    file: &ProbedInstructionFile,
    max_source_bytes: f64,
    io: &dyn InstructionIo,
) -> Option<LoadedInstructionFile> {
    let content = read_bounded(&file.absolute_path, file.size, max_source_bytes, io).await?;
    Some(LoadedInstructionFile {
        absolute_path: file.absolute_path.clone(),
        display_path: file.display_path.clone(),
        content,
        version: file.version.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u028b::testkit::MemoryIo;

    fn discover_options(cwd: &str) -> DiscoverOptions {
        DiscoverOptions {
            cwd: cwd.to_string(),
            dsh_home: Some("/home/user/.dsh".to_string()),
            agents_home: Some("/home/user/.agents".to_string()),
            ..DiscoverOptions::default()
        }
    }

    #[test]
    fn loads_user_global_first_then_root_to_cwd_in_precedence_order() {
        dsh_prelude::futures::executor::block_on(async {
            let mut io = MemoryIo::new();
            io.markers.insert("/repo/.git".to_string());
            io.write("/home/user/.dsh/AGENTS.md", "home rules");
            io.write("/home/user/.agents/AGENTS.md", "shared rules");
            io.write("/repo/AGENTS.md", "root rules");
            io.write("/repo/pkg/AGENTS.md", "package rules");
            io.write("/repo/pkg/CLAUDE.md", "claude rules");
            io.write("/repo/pkg/AGENTS.local.md", "local rules");

            let found = discover_baseline_instruction_files(&discover_options("/repo/pkg"), &io)
                .await
                .unwrap();
            let displays: Vec<&str> = found
                .iter()
                .map(|file| file.display_path.as_str())
                .collect();
            assert_eq!(
                displays,
                vec![
                    "$DSH_HOME/AGENTS.md",
                    "$DSH_AGENTS_HOME/AGENTS.md",
                    "AGENTS.md",
                    "pkg/AGENTS.md",
                    "pkg/CLAUDE.md",
                    "pkg/AGENTS.local.md",
                ]
            );
        })
    }

    #[test]
    fn git_file_marker_stops_upward_search() {
        dsh_prelude::futures::executor::block_on(async {
            let mut io = MemoryIo::new();
            io.markers.insert("/repo/.git".to_string());
            io.write("/AGENTS.md", "above root");
            io.write("/repo/AGENTS.md", "root rules");
            let found = discover_baseline_instruction_files(&discover_options("/repo/pkg"), &io)
                .await
                .unwrap();
            assert!(!found.iter().any(|file| file.absolute_path == "/AGENTS.md"));
        })
    }

    #[test]
    fn dedup_collapses_same_directory_trimmed_duplicates() {
        dsh_prelude::futures::executor::block_on(async {
            let files = vec![
                LoadedInstructionFile {
                    absolute_path: "/repo/AGENTS.md".to_string(),
                    display_path: "AGENTS.md".to_string(),
                    content: "rules\n".to_string(),
                    version: None,
                },
                LoadedInstructionFile {
                    absolute_path: "/repo/CLAUDE.md".to_string(),
                    display_path: "CLAUDE.md".to_string(),
                    content: "  rules".to_string(),
                    version: None,
                },
            ];
            let kept = dedup_instruction_files_by_candidate_group(&files);
            assert_eq!(kept.len(), 1);
            assert_eq!(kept[0].display_path, "AGENTS.md");
        })
    }

    #[test]
    fn read_cap_drops_oversized_sources() {
        dsh_prelude::futures::executor::block_on(async {
            let mut io = MemoryIo::new();
            io.markers.insert("/repo/.git".to_string());
            io.write("/repo/AGENTS.md", &"x".repeat(2048));
            let loaded = load_baseline_instruction_set(
                &LoadOptions {
                    discover: discover_options("/repo"),
                    max_bytes: 65536.0,
                    max_source_bytes: Some(1024.0),
                    replace_previous_baseline: None,
                },
                &io,
            )
            .await
            .unwrap();
            assert!(loaded.is_none());
        })
    }

    #[test]
    fn empty_replacement_renders_empty_frame() {
        dsh_prelude::futures::executor::block_on(async {
            let io = MemoryIo::new();
            let loaded = load_baseline_instruction_set(
                &LoadOptions {
                    discover: discover_options("/tmp/nowhere"),
                    max_bytes: 65536.0,
                    max_source_bytes: None,
                    replace_previous_baseline: Some(true),
                },
                &io,
            )
            .await
            .unwrap()
            .expect("replacement baseline is explicit even when empty");
            assert!(
                loaded
                    .rendered
                    .text
                    .contains("No workspace instructions are currently active.")
            );
        })
    }

    #[test]
    fn host_io_discovers_real_files() {
        dsh_prelude::futures::executor::block_on(async {
            let base = std::env::temp_dir().join(format!(
                "dsh-agent-instr-host-{}",
                dsh_prelude::uuid::Uuid::new_v4().simple()
            ));
            let root = base.join("repo");
            let sub = root.join("pkg");
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::create_dir_all(root.join(".git")).unwrap();
            std::fs::write(root.join("AGENTS.md"), "root rules").unwrap();
            std::fs::write(sub.join("AGENTS.md"), "sub rules").unwrap();

            let io = HostInstructionIo;
            let root_str = root.to_string_lossy().into_owned();
            let sub_str = sub.to_string_lossy().into_owned();
            let project_root = find_project_root(&sub_str, &[".git".to_string()], &io)
                .await
                .unwrap();
            assert_eq!(project_root, root_str);
            let found = discover_baseline_instruction_files(
                &DiscoverOptions {
                    cwd: sub_str,
                    dsh_home: Some(base.join("dsh").to_string_lossy().into_owned()),
                    agents_home: Some(base.join("agents").to_string_lossy().into_owned()),
                    ..DiscoverOptions::default()
                },
                &io,
            )
            .await
            .unwrap();
            let contents: Vec<String> =
                found.iter().map(|file| file.display_path.clone()).collect();
            assert_eq!(
                contents,
                vec!["AGENTS.md".to_string(), "pkg/AGENTS.md".to_string()]
            );
            let _ = std::fs::remove_dir_all(&base);
        })
    }

    #[test]
    fn ancestor_chain_orders_broadest_first() {
        assert_eq!(
            ancestor_chain("/a", "/a/b/c"),
            vec!["/a".to_string(), "/a/b".to_string(), "/a/b/c".to_string()]
        );
    }

    #[test]
    fn descendant_dirs_between_bounds_to_root() {
        assert_eq!(
            descendant_dirs_between("/a/b", "c/d/AGENTS.md"),
            vec!["/a/b/c".to_string(), "/a/b/c/d".to_string()]
        );
        assert!(descendant_dirs_between("/a/b", "/elsewhere/x").is_empty());
        assert!(descendant_dirs_between("/a/b", "AGENTS.md").is_empty());
    }
}
