//! Behavior tests for the filesystem skill provider port.

use std::collections::HashSet;
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dsh_prelude::async_trait;
use dsh_prelude::tokio;

use super::*;

static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let unique = format!(
            "dsh-u040b-{name}-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system time")
                .as_nanos(),
            NEXT_TEMP.fetch_add(1, Ordering::SeqCst)
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).expect("create temp dir");
        let path = fs::canonicalize(path).expect("canonical temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn join(&self, child: &str) -> PathBuf {
        self.0.join(child)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn block_on<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(future)
}

fn write_skill(root: &Path, name: &str, description: &str, body: &str) {
    let directory = root.join(name);
    fs::create_dir_all(&directory).expect("create skill directory");
    fs::write(
        directory.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n"),
    )
    .expect("write skill");
}

fn write_flat_skill(root: &Path, name: &str, description: &str, body: &str) {
    fs::create_dir_all(root).expect("create flat root");
    fs::write(
        root.join(format!("{name}.md")),
        format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n"),
    )
    .expect("write flat skill");
}

#[derive(Default)]
struct MemoryLogger {
    warnings: Mutex<Vec<String>>,
}

impl SkillLogger for MemoryLogger {
    fn warn(&self, message: &str) {
        self.warnings
            .lock()
            .expect("logger warnings")
            .push(message.to_owned());
    }
}

impl MemoryLogger {
    fn warnings(&self) -> Vec<String> {
        self.warnings.lock().expect("logger warnings").clone()
    }
}

fn root(path: &Path, source: &str, rank: u32) -> SkillRoot {
    SkillRoot {
        path: path.to_string_lossy().into_owned(),
        source: source.to_owned(),
        rank,
        skip_system: None,
        project_root: None,
        trusted_host: None,
    }
}

fn config(home: &Path, watch: bool) -> Config {
    Config {
        dsh_home: Some(home.join(".dsh").to_string_lossy().into_owned()),
        agents_home: Some(home.join(".agents").to_string_lossy().into_owned()),
        watch: Some(watch),
        ..Config::default()
    }
}

#[test]
fn skill_names_use_the_public_kebab_case_grammar() {
    assert!(is_skill_name("a"));
    assert!(is_skill_name("skill-name-2"));
    assert!(!is_skill_name(""));
    assert!(!is_skill_name("Bad_Name"));
    assert!(!is_skill_name("-bad"));
    assert!(!is_skill_name("bad-"));
    assert!(!is_skill_name("bad--name"));
}

#[test]
fn frontmatter_accepts_documented_booleans_and_rejects_legacy_or_invalid_values() {
    let truthy = ["true", "TRUE", "\"true\"", "yes", "ON", "1", "\"1\""];
    let falsy = ["false", "FALSE", "\"false\"", "no", "OFF", "0", "\"0\""];
    for (index, value) in truthy.iter().enumerate() {
        let raw = format!(
            "---\nname: truthy-{index}\ndescription: Truthy\ndisable-model-invocation: {value}\n---\n\nBody.\n"
        );
        let document = parse_frontmatter(&raw)
            .expect("valid YAML")
            .expect("frontmatter object");
        let policy = parse_invocation_policy(&document.data).expect("truthy spelling");
        assert!(!policy.model_invocable);
        assert!(policy.user_invocable);
    }
    for (index, value) in falsy.iter().enumerate() {
        let raw = format!(
            "---\nname: falsy-{index}\ndescription: Falsy\nuser-invocable: {value}\n---\n\nBody.\n"
        );
        let document = parse_frontmatter(&raw)
            .expect("valid YAML")
            .expect("frontmatter object");
        let policy = parse_invocation_policy(&document.data).expect("falsy spelling");
        assert!(policy.model_invocable);
        assert!(!policy.user_invocable);
    }
    for (legacy, canonical) in [
        ("disableModelInvocation", "disable-model-invocation"),
        ("modelInvocable", "disable-model-invocation"),
        ("userInvocable", "user-invocable"),
    ] {
        let raw = format!("---\nname: legacy\ndescription: Legacy\n{legacy}: true\n---\n\nBody.\n");
        let document = parse_frontmatter(&raw)
            .expect("valid YAML")
            .expect("frontmatter object");
        let error = parse_invocation_policy(&document.data).expect_err("legacy key rejected");
        assert_eq!(
            error.message(),
            format!("frontmatter field \"{legacy}\" is unsupported; use \"{canonical}\"")
        );
    }
    let raw = "---\nname: bad\ndescription: Bad\ndisable-model-invocation: maybe\n---\n\nBody.\n";
    let document = parse_frontmatter(raw)
        .expect("valid YAML")
        .expect("frontmatter object");
    assert_eq!(
        parse_invocation_policy(&document.data)
            .expect_err("invalid boolean")
            .message(),
        "frontmatter field \"disable-model-invocation\" must be a boolean"
    );
}

#[test]
fn frontmatter_supports_crlf_block_scalars_and_delimiter_like_content() {
    let crlf = [
        "---",
        "name: crlf-skill",
        "description: CRLF skill",
        "metadata:",
        "  marker: \"----\"",
        "---",
        "",
        "CRLF body.",
    ]
    .join("\r\n");
    let document = parse_frontmatter(&crlf)
        .expect("valid CRLF YAML")
        .expect("frontmatter object");
    assert_eq!(document.body.trim(), "CRLF body.");
    assert_eq!(
        optional_metadata(&document.data)
            .and_then(|metadata| metadata.get("marker").cloned())
            .and_then(|value| value.as_str().map(str::to_owned)),
        Some("----".to_owned())
    );

    let block = [
        "---",
        "name: block-skill",
        "description: |",
        "  Includes a ---- marker that is not a delimiter.",
        "---",
        "",
        "Block body.",
    ]
    .join("\n");
    let document = parse_frontmatter(&block)
        .expect("valid block YAML")
        .expect("frontmatter object");
    assert_eq!(
        string_field(&document.data, "description"),
        Some("Includes a ---- marker that is not a delimiter.\n".to_owned())
    );
    assert_eq!(document.body.trim(), "Block body.");
}

#[test]
fn discovery_parses_flat_and_directory_skills_and_filters_invalid_files() {
    block_on(async {
        let temp = TempDir::new("discovery");
        let root_path = temp.join("skills");
        write_flat_skill(
            &root_path,
            "flat-skill",
            "flat description",
            "Flat instructions.",
        );
        fs::write(
            root_path.join("rich-skill.md"),
            [
                "---",
                "name: rich-skill",
                "description: rich description",
                "whenToUse: For richer local parsing",
                "disable-model-invocation: off",
                "user-invocable: YES",
                "metadata:",
                "  owner: tests",
                "---",
                "",
                "Rich body.",
            ]
            .join("\n"),
        )
        .expect("write rich skill");
        fs::write(
            root_path.join("bad.md"),
            "---\nname: Bad_Name\ndescription: bad\n---\n\nbad",
        )
        .expect("write invalid name");
        fs::write(
            root_path.join("missing-description.md"),
            "---\nname: missing-description\n---\n\nbad",
        )
        .expect("write missing description");
        fs::write(root_path.join("plain-markdown.md"), "# Notes\nNot a skill.")
            .expect("write plain markdown");
        fs::write(
            root_path.join("open-frontmatter.md"),
            "---\nname: open-frontmatter",
        )
        .expect("write open frontmatter");
        fs::write(root_path.join("non-object.md"), "---\n[]\n---\n\nbad").expect("write nonobject");
        fs::write(root_path.join("notes.txt"), "ignored").expect("write txt");
        fs::create_dir_all(root_path.join("not-a-skill")).expect("create non skill");
        write_skill(
            &root_path,
            "user-only-skill",
            "user-only description",
            "User-only.",
        );
        fs::write(
            root_path.join("user-only-skill/SKILL.md"),
            "---\nname: user-only-skill\ndescription: user-only description\ndisable-model-invocation: true\n---\n\nUser-only.\n",
        )
        .expect("write user-only policy");
        write_skill(
            &root_path,
            "model-only-skill",
            "model-only description",
            "Model-only.",
        );
        fs::write(
            root_path.join("model-only-skill/SKILL.md"),
            "---\nname: model-only-skill\ndescription: model-only description\nuser-invocable: false\n---\n\nModel-only.\n",
        )
        .expect("write model-only policy");

        let logger = MemoryLogger::default();
        let skill_root = root(&root_path, "user-dsh", USER_DSH_RANK);
        let candidates = discover_root(&skill_root, None, "filesystem", &logger)
            .await
            .expect("discover root");
        let names = candidates
            .iter()
            .map(|candidate| candidate.summary.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "flat-skill",
                "model-only-skill",
                "rich-skill",
                "user-only-skill"
            ]
        );
        let rich = candidates
            .iter()
            .find(|candidate| candidate.summary.name == "rich-skill")
            .expect("rich candidate");
        assert_eq!(
            rich.summary.when_to_use.as_deref(),
            Some("For richer local parsing")
        );
        assert_eq!(
            rich.metadata
                .as_ref()
                .and_then(|metadata| metadata.get("owner"))
                .and_then(|value| value.as_str()),
            Some("tests")
        );
        assert!(rich.summary.invocation.model_invocable);
        assert!(rich.summary.invocation.user_invocable);
        let user_only = candidates
            .iter()
            .find(|candidate| candidate.summary.name == "user-only-skill")
            .expect("user-only candidate");
        assert!(!user_only.summary.invocation.model_invocable);
        assert!(user_only.summary.invocation.user_invocable);
        let model_only = candidates
            .iter()
            .find(|candidate| candidate.summary.name == "model-only-skill")
            .expect("model-only candidate");
        assert!(model_only.summary.invocation.model_invocable);
        assert!(!model_only.summary.invocation.user_invocable);
        assert!(
            logger
                .warnings()
                .iter()
                .any(|warning| warning.contains("invalid skill name \"Bad_Name\""))
        );
    });
}

#[cfg(unix)]
#[test]
fn discovery_publishes_real_file_paths_and_preserves_symlink_resource_roots() {
    block_on(async {
        let temp = TempDir::new("symlinks");
        let external = temp.join("external");
        let root_path = temp.join("skills");
        fs::create_dir_all(&root_path).expect("root");
        write_skill(&external, "linked-dir", "Linked directory", "Linked body.");
        write_flat_skill(&external, "linked-flat", "Linked flat", "Flat body.");
        std::os::unix::fs::symlink(external.join("linked-dir"), root_path.join("linked-dir"))
            .expect("directory symlink");
        std::os::unix::fs::symlink(
            external.join("linked-flat.md"),
            root_path.join("linked-flat.md"),
        )
        .expect("file symlink");
        std::os::unix::fs::symlink(external.join("missing"), root_path.join("broken-link"))
            .expect("broken symlink");

        let logger = MemoryLogger::default();
        let skill_root = root(&root_path, "user-dsh", USER_DSH_RANK);
        let candidates = discover_root(&skill_root, None, "filesystem", &logger)
            .await
            .expect("discover symlinks");
        let names = candidates
            .iter()
            .map(|candidate| candidate.summary.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["linked-dir", "linked-flat"]);
        let linked_dir = candidates
            .iter()
            .find(|candidate| candidate.summary.name == "linked-dir")
            .expect("linked directory candidate");
        assert_eq!(
            linked_dir.summary.path.as_deref(),
            Some(
                external
                    .join("linked-dir/SKILL.md")
                    .to_string_lossy()
                    .as_ref()
            )
        );
        assert_eq!(
            linked_dir.summary.resource_base,
            Some(SkillResourceBase::Directory {
                path: root_path.join("linked-dir").to_string_lossy().into_owned(),
            })
        );
    });
}

#[test]
fn provider_discovers_project_custom_user_and_bundled_roots_in_stable_order() {
    block_on(async {
        let home = TempDir::new("provider-home");
        let project = TempDir::new("provider-project");
        let custom = TempDir::new("provider-custom");
        let bundled = TempDir::new("provider-bundled");
        fs::create_dir_all(project.join(".git")).expect("git root");
        write_skill(
            &project.join(".dsh/skills"),
            "same",
            "project dsh skill",
            "Project.",
        );
        write_skill(
            &project.join(".agents/skills"),
            "same",
            "project agents skill",
            "Agents.",
        );
        write_skill(custom.path(), "same", "custom skill", "Custom.");
        write_skill(&home.join(".dsh/skills"), "same", "user dsh skill", "User.");
        write_skill(
            &home.join(".agents/skills"),
            "same",
            "user agents skill",
            "Shared.",
        );
        write_skill(bundled.path(), "same", "bundled skill", "Bundled.");
        write_skill(
            bundled.path(),
            "bundled-only",
            "bundled only",
            "Bundled only.",
        );

        let mut provider_config = config(home.path(), false);
        provider_config.custom_skill_dirs =
            Some(vec![custom.path().to_string_lossy().into_owned()]);
        provider_config.bundled_skill_dir = Some(bundled.path().to_string_lossy().into_owned());
        let provider = FileSystemSkillProvider::new(SkillProviderControl::noop(), provider_config)
            .expect("provider");
        let output = provider
            .list(SkillLookupOptions {
                cwd: Some(project.join("src").to_string_lossy().into_owned()),
                signal: None,
            })
            .await
            .expect("list");
        assert!(output.complete());
        let sources = output
            .candidates()
            .iter()
            .filter(|candidate| candidate.summary.name == "same")
            .map(|candidate| candidate.summary.source.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            sources,
            [
                "project-dsh",
                "project-agents",
                "custom",
                "user-dsh",
                "user-agents",
                "bundled"
            ]
        );
        let ranks = output
            .candidates()
            .iter()
            .filter(|candidate| candidate.summary.name == "same")
            .map(|candidate| candidate.rank)
            .collect::<Vec<_>>();
        assert_eq!(ranks, [100, 200, 300, 400, 500, 600]);
        let bundled_candidate = output
            .candidates()
            .iter()
            .find(|candidate| candidate.summary.name == "bundled-only")
            .expect("bundled candidate");
        let loaded = provider
            .get(bundled_candidate, SkillLookupOptions::default())
            .await
            .expect("load")
            .expect("bundled definition");
        assert_eq!(loaded.content, "Bundled only.");
        assert_eq!(loaded.summary.source, "bundled");
    });
}

#[test]
fn provider_marks_unexpected_native_skill_reads_incomplete_without_losing_other_roots() {
    block_on(async {
        let home = TempDir::new("incomplete");
        let broken_file = home.join(".agents/skills/broken-skill/SKILL.md");
        fs::create_dir_all(&broken_file).expect("SKILL.md as directory");
        write_skill(
            &home.join(".dsh/skills"),
            "healthy-skill",
            "Healthy native root",
            "Healthy.",
        );
        let logger = Arc::new(MemoryLogger::default());
        let provider = FileSystemSkillProvider::with_dependencies(
            SkillProviderControl::noop(),
            config(home.path(), false),
            None,
            logger.clone(),
        )
        .expect("provider");
        let output = provider
            .list(SkillLookupOptions::default())
            .await
            .expect("list");
        assert!(!output.complete());
        assert_eq!(
            output
                .candidates()
                .iter()
                .map(|candidate| candidate.summary.name.as_str())
                .collect::<Vec<_>>(),
            ["healthy-skill"]
        );
        assert!(
            logger
                .warnings()
                .iter()
                .any(|warning| warning.contains("skill root") && warning.contains("SKILL.md"))
        );
    });
}

#[test]
fn provider_loading_returns_none_after_a_skill_disappears() {
    block_on(async {
        let home = TempDir::new("disappears");
        let root_path = home.join(".dsh/skills");
        write_flat_skill(
            &root_path,
            "flat-skill",
            "flat description",
            "Flat instructions.",
        );
        let provider =
            FileSystemSkillProvider::new(SkillProviderControl::noop(), config(home.path(), false))
                .expect("provider");
        let output = provider
            .list(SkillLookupOptions::default())
            .await
            .expect("list");
        let candidate = output
            .candidates()
            .iter()
            .find(|candidate| candidate.summary.name == "flat-skill")
            .expect("flat candidate")
            .clone();
        fs::remove_file(root_path.join("flat-skill.md")).expect("remove flat skill");
        assert!(
            provider
                .get(&candidate, SkillLookupOptions::default())
                .await
                .expect("load after removal")
                .is_none()
        );
    });
}

#[test]
fn watcher_observes_stable_additions_and_changes_until_repeated_disposal() {
    block_on(async {
        let home = TempDir::new("watcher");
        let invalidations = Arc::new(AtomicUsize::new(0));
        let callback_invalidations = invalidations.clone();
        let control = SkillProviderControl::new(AbortController::new().signal(), move || {
            callback_invalidations.fetch_add(1, Ordering::SeqCst);
        });
        let mut provider_config = config(home.path(), true);
        provider_config.watch_stability_threshold_ms = Some(20.0);
        provider_config.watch_poll_interval_ms = Some(10.0);
        let provider = FileSystemSkillProvider::new(control, provider_config).expect("provider");
        let output = provider
            .list(SkillLookupOptions::default())
            .await
            .expect("initial list");
        assert!(output.candidates().is_empty());

        let root_path = home.join(".agents/skills");
        write_skill(
            &root_path,
            "watched-skill",
            "First description",
            "First body.",
        );
        tokio::time::timeout(Duration::from_secs(2), async {
            while invalidations.load(Ordering::SeqCst) == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("addition invalidation");
        let first = invalidations.load(Ordering::SeqCst);

        write_skill(
            &root_path,
            "watched-skill",
            "Second description",
            "Second body.",
        );
        tokio::time::timeout(Duration::from_secs(2), async {
            while invalidations.load(Ordering::SeqCst) <= first {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("change invalidation");

        let first_dispose = provider.clone();
        let disposal = tokio::spawn(async move { first_dispose.dispose().await });
        provider.dispose().await;
        disposal.await.expect("concurrent disposal");
        provider.dispose().await;
        let after_dispose = invalidations.load(Ordering::SeqCst);
        write_skill(&root_path, "late-skill", "Late", "Late.");
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(invalidations.load(Ordering::SeqCst), after_dispose);
    });
}

#[test]
fn first_party_mutation_paths_are_filtered_like_the_typescript_predicates() {
    let user_root = SkillRoot {
        skip_system: Some(true),
        ..root(Path::new("/home/example/.dsh/skills"), "user-dsh", 400)
    };
    assert!(is_potential_skill_path(
        &user_root,
        "/home/example/.dsh/skills/flat.md"
    ));
    assert!(is_potential_skill_path(
        &user_root,
        "/home/example/.dsh/skills/bundle/SKILL.md"
    ));
    assert!(!is_potential_skill_path(
        &user_root,
        "/home/example/.dsh/skills/.system/SKILL.md"
    ));
    assert!(!is_potential_skill_path(
        &user_root,
        "/home/example/.dsh/skills/bundle/references/notes.md"
    ));
    assert!(!is_potential_skill_path(
        &user_root,
        "/home/example/outside.md"
    ));
    assert!(is_relevant_watch_event(
        &user_root,
        SkillWatchEvent::AddDir,
        "/home/example/.dsh/skills/new-bundle"
    ));
    assert!(!is_relevant_watch_event(
        &user_root,
        SkillWatchEvent::Change,
        "/home/example/.dsh/skills/new-bundle"
    ));
    assert_eq!(mutation_tool_name_for_actor(Some("edit")), Some("edit"));
    assert_eq!(mutation_tool_name_for_actor(Some("write")), Some("write"));
    assert_eq!(mutation_tool_name_for_actor(Some("read")), None);
}

#[test]
fn watcher_tunables_are_validated_at_provider_load() {
    for (field, configure) in [
        ("watchMaxProjects", 0.0),
        ("watchPollIntervalMs", 1.5),
        ("watchStabilityThresholdMs", 0.0),
    ] {
        let mut provider_config = Config::default();
        match field {
            "watchMaxProjects" => provider_config.watch_max_projects = Some(configure),
            "watchPollIntervalMs" => provider_config.watch_poll_interval_ms = Some(configure),
            _ => provider_config.watch_stability_threshold_ms = Some(configure),
        }
        let error = FileSystemSkillProvider::new(SkillProviderControl::noop(), provider_config)
            .expect_err("invalid tunable");
        assert_eq!(
            error.message(),
            format!("skill-filesystem: {field} must be a positive integer")
        );
    }
}

struct TestFs {
    fail_list: Mutex<HashSet<String>>,
    fail_read: Mutex<HashSet<String>>,
    missing_read: Mutex<HashSet<String>>,
}

impl TestFs {
    fn new() -> Self {
        Self {
            fail_list: Mutex::new(HashSet::new()),
            fail_read: Mutex::new(HashSet::new()),
            missing_read: Mutex::new(HashSet::new()),
        }
    }
}

#[async_trait]
impl FileSystem for TestFs {
    async fn resolve(&self, path: &str) -> std::result::Result<FsTarget, FileSystemError> {
        Ok(FsTarget {
            target_key: path.to_owned(),
            display_path: path.to_owned(),
        })
    }

    async fn stat(
        &self,
        target: &FsTarget,
        _signal: Option<AbortSignal>,
    ) -> std::result::Result<Option<FsInfo>, FileSystemError> {
        let metadata = match tokio::fs::metadata(&target.display_path).await {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(FileSystemError::plain(error.to_string())),
        };
        Ok(Some(FsInfo {
            kind: if metadata.is_file() {
                FsEntryKind::File
            } else if metadata.is_dir() {
                FsEntryKind::Directory
            } else {
                FsEntryKind::Other
            },
            size: metadata.len(),
        }))
    }

    async fn read_text(
        &self,
        target: &FsTarget,
        _signal: Option<AbortSignal>,
    ) -> std::result::Result<String, FileSystemError> {
        if self
            .fail_read
            .lock()
            .expect("fail read")
            .contains(&target.display_path)
        {
            return Err(FileSystemError::plain("read temporarily failed"));
        }
        if self
            .missing_read
            .lock()
            .expect("missing read")
            .contains(&target.display_path)
        {
            return Err(FileSystemError::coded(
                "read failed",
                "FS_NOT_FOUND".to_owned(),
            ));
        }
        let bytes = tokio::fs::read(&target.display_path)
            .await
            .map_err(|error| FileSystemError::plain(error.to_string()))?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn list_dir(
        &self,
        target: &FsTarget,
    ) -> std::result::Result<Vec<FsDirEntry>, FileSystemError> {
        if self
            .fail_list
            .lock()
            .expect("fail list")
            .contains(&target.display_path)
        {
            return Err(FileSystemError::plain("list temporarily failed"));
        }
        let mut entries = match tokio::fs::read_dir(&target.display_path).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(FileSystemError::coded(
                    error.to_string(),
                    "ENOENT".to_owned(),
                ));
            }
            Err(error) => return Err(FileSystemError::plain(error.to_string())),
        };
        let mut result = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|error| FileSystemError::plain(error.to_string()))?
        {
            let kind = entry
                .file_type()
                .await
                .map_err(|error| FileSystemError::plain(error.to_string()))?;
            let path = entry.path();
            result.push(FsDirEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                kind: if kind.is_dir() {
                    FsEntryKind::Directory
                } else if kind.is_file() {
                    FsEntryKind::File
                } else if kind.is_symlink() {
                    FsEntryKind::Symlink
                } else {
                    FsEntryKind::Other
                },
                target: FsTarget {
                    target_key: path.to_string_lossy().into_owned(),
                    display_path: path.to_string_lossy().into_owned(),
                },
            });
        }
        Ok(result)
    }

    fn process_path(&self, target: &FsTarget) -> String {
        target.target_key.clone()
    }
}

#[test]
fn filesystem_service_transient_failures_are_incomplete_and_confirmed_absence_is_complete() {
    block_on(async {
        let home = TempDir::new("service-failures");
        let root_path = home.join(".agents/skills");
        write_skill(&root_path, "stable-skill", "Stable skill", "Stable body.");
        let fs = Arc::new(TestFs::new());
        fs.fail_list
            .lock()
            .expect("fail list")
            .insert(root_path.to_string_lossy().into_owned());
        let provider = FileSystemSkillProvider::with_dependencies(
            SkillProviderControl::noop(),
            config(home.path(), false),
            Some(fs.clone()),
            Arc::new(MemoryLogger::default()),
        )
        .expect("provider");
        let output = provider
            .list(SkillLookupOptions::default())
            .await
            .expect("transient list");
        assert!(!output.complete());
        assert!(output.candidates().is_empty());

        fs.fail_list.lock().expect("fail list").clear();
        let output = provider
            .list(SkillLookupOptions::default())
            .await
            .expect("recovered list");
        assert!(output.complete());
        assert_eq!(output.candidates().len(), 1);
        let candidate = output.candidates()[0].clone();
        let skill_path = root_path.join("stable-skill/SKILL.md");
        fs.missing_read
            .lock()
            .expect("missing read")
            .insert(skill_path.to_string_lossy().into_owned());
        let output = provider
            .list(SkillLookupOptions::default())
            .await
            .expect("missing read list");
        assert!(output.complete());
        assert!(output.candidates().is_empty());
        fs.missing_read.lock().expect("missing read").clear();
        assert_eq!(
            provider
                .get(&candidate, SkillLookupOptions::default())
                .await
                .expect("load recovered")
                .expect("definition")
                .content,
            "Stable body."
        );
    });
}

#[test]
fn preaborted_lookup_cancels_discovery_and_loading() {
    block_on(async {
        let home = TempDir::new("cancelled");
        write_skill(
            &home.join(".dsh/skills"),
            "abortable-skill",
            "Abortable",
            "Body.",
        );
        let provider =
            FileSystemSkillProvider::new(SkillProviderControl::noop(), config(home.path(), false))
                .expect("provider");
        let controller = AbortController::new();
        controller.abort();
        let error = provider
            .list(SkillLookupOptions {
                cwd: None,
                signal: Some(controller.signal()),
            })
            .await
            .expect_err("aborted list");
        assert_eq!(error.message(), "operation aborted");
    });
}

struct FakeRegistry {
    provider: Mutex<Option<Arc<FileSystemSkillProvider>>>,
    invalidations: Arc<AtomicUsize>,
}

impl SkillProviderRegistryPort for FakeRegistry {
    fn register_provider(
        &self,
        factory: Box<dyn Fn(SkillProviderControl) -> Arc<FileSystemSkillProvider> + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send + Sync> {
        let invalidations = self.invalidations.clone();
        let control = SkillProviderControl::new(AbortController::new().signal(), move || {
            invalidations.fetch_add(1, Ordering::SeqCst);
        });
        let provider = factory(control);
        *self.provider.lock().expect("fake provider") = Some(provider);
        Box::new(|| {})
    }
}

struct FakeObservations {
    listener: Mutex<Option<Box<dyn Fn(String, Option<String>) + Send + Sync>>>,
}

impl FilesystemObservationPort for FakeObservations {
    fn on_fs_observed(
        &self,
        listener: Box<dyn Fn(String, Option<String>) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send + Sync> {
        *self.listener.lock().expect("fake listener") = Some(listener);
        Box::new(|| {})
    }
}

impl FakeObservations {
    fn emit(&self, path: String, actor: Option<String>) {
        if let Some(listener) = self.listener.lock().expect("fake listener").as_ref() {
            listener(path, actor);
        }
    }
}

struct FakeHost {
    registry: Arc<FakeRegistry>,
    observations: Arc<FakeObservations>,
    logger: Arc<MemoryLogger>,
}

impl SkillFilesystemHost for FakeHost {
    fn skills(&self) -> Arc<dyn SkillProviderRegistryPort> {
        self.registry.clone()
    }

    fn fs_observations(&self) -> Arc<dyn FilesystemObservationPort> {
        self.observations.clone()
    }

    fn file_system(&self) -> Option<Arc<dyn FileSystem>> {
        None
    }

    fn logger(&self) -> Arc<dyn SkillLogger> {
        self.logger.clone()
    }
}

#[test]
fn apply_registers_provider_and_wires_first_party_observation_invalidation() {
    block_on(async {
        let home = TempDir::new("apply");
        let root_path = home.join(".agents/skills");
        write_skill(&root_path, "observed-skill", "Observed", "Body.");
        let registry = Arc::new(FakeRegistry {
            provider: Mutex::new(None),
            invalidations: Arc::new(AtomicUsize::new(0)),
        });
        let observations = Arc::new(FakeObservations {
            listener: Mutex::new(None),
        });
        let host = FakeHost {
            registry: registry.clone(),
            observations: observations.clone(),
            logger: Arc::new(MemoryLogger::default()),
        };
        let handle = apply(&host, config(home.path(), false)).expect("apply");
        let provider = registry
            .provider
            .lock()
            .expect("fake provider")
            .clone()
            .expect("factory invoked");
        let output = provider
            .list(SkillLookupOptions::default())
            .await
            .expect("list");
        assert_eq!(output.candidates().len(), 1);
        let skill_path = root_path.join("observed-skill/SKILL.md");
        observations.emit(
            skill_path.to_string_lossy().into_owned(),
            Some("read".to_owned()),
        );
        assert_eq!(registry.invalidations.load(Ordering::SeqCst), 0);
        observations.emit(
            skill_path.to_string_lossy().into_owned(),
            Some("write".to_owned()),
        );
        assert_eq!(registry.invalidations.load(Ordering::SeqCst), 1);
        handle.dispose().await;
    });
}

#[test]
fn canonicalize_watch_path_resolves_the_deepest_existing_ancestor() {
    block_on(async {
        let temp = TempDir::new("canonical");
        let missing = temp.join("later/child/SKILL.md");
        let canonical = canonicalize_watch_path(&missing)
            .await
            .expect("canonical missing path");
        assert_eq!(canonical, temp.path().join("later/child/SKILL.md"));
    });
}
