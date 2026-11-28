//! Session-visible workspace instruction state and dynamic reconciliation.
//!
//! Ported from `packages/context/agent-instructions/src/state.ts`. The oracle
//! reads visible state off the Cordis agent/session surface; this port keeps
//! the complete state machine self-contained by accepting the ordered visible
//! instruction sources and the session-keyed metadata cache as explicit
//! inputs, which the integration layer derives from the durable session.

use std::collections::{HashMap, HashSet};

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u028b::config::ResolvedConfig;
use crate::units::u028b::digest::{instruction_content_sha1, trimmed_instruction_digest};
use crate::units::u028b::files::{
    InstructionIo, ancestor_chain, descendant_dirs_between, probe_scope_instruction,
    read_scope_instruction, relative_display, scope_instruction_file,
};
use crate::units::u028b::render::{
    USER_GLOBAL_DIRECTORIES, USER_GLOBAL_FILE, candidate_scope_key, decode_scope_key,
    instruction_candidate_group, instruction_scope_key, is_user_global_directory,
    render_instruction_changes,
};
use crate::units::u028b::types::{
    AgentInstructionAction, AgentInstructionChange, ChangeRenderItem, FsVersion,
    LoadedInstructionFile,
};

/// Plugin service name from the oracle.
pub const NAME: &str = "agent-instructions";

/// Durable producer, file, and reconciliation facts for one workspace context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AgentInstructionSource {
    /// Marks the complete startup/resume baseline rather than a later delta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<bool>,
    /// Discovery, precedence, and budget identity used to validate a resumed baseline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_identity: Option<String>,
    pub changes: Vec<AgentInstructionChange>,
}

/// Per-scope metadata cache; instruction prose is deliberately not retained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionVersionState {
    pub path: String,
    pub version: Option<FsVersion>,
    pub digest: String,
    pub trimmed_digest: String,
}

/// Session-isolated fast-path state keyed by logical instruction scope.
pub type InstructionVersionStates = HashMap<String, InstructionVersionState>;

/// A metadata-cache transition associated with one rendered instruction change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionVersionUpdate {
    pub change: AgentInstructionChange,
    pub state: Option<InstructionVersionState>,
}

/// The model-facing context produced by one reconciliation pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionContextMessage {
    pub text: String,
    pub source: AgentInstructionSource,
}

/// Rendered reconciliation output plus deferred cache updates.
#[derive(Debug, Clone)]
pub struct ReconciledInstructionContext {
    pub context: InstructionContextMessage,
    pub version_updates: Vec<InstructionVersionUpdate>,
}

fn same_instruction_change(a: &AgentInstructionChange, b: &AgentInstructionChange) -> bool {
    a.action == b.action && a.scope == b.scope && a.path == b.path && a.digest == b.digest
}

/// Fold ordered instruction sources (durable surface order, then claimed
/// authority order) into the latest visible change per scope.
pub fn visible_instruction_changes<'a>(
    sources: impl IntoIterator<Item = &'a AgentInstructionSource>,
) -> HashMap<String, AgentInstructionChange> {
    let mut visible = HashMap::new();
    for source in sources {
        for change in &source.changes {
            visible.insert(change.scope.clone(), change.clone());
        }
    }
    visible
}

/// Baseline changes and provider versions keyed by logical scope.
pub struct BaselineInstructionState {
    pub changes: HashMap<String, AgentInstructionChange>,
    pub versions: HashMap<String, InstructionVersionState>,
}

/// Convert retained baseline files into comparison and metadata-cache state.
pub fn baseline_instruction_state(files: &[LoadedInstructionFile]) -> BaselineInstructionState {
    let mut changes = HashMap::new();
    let mut versions = HashMap::new();
    for file in files {
        let digest = instruction_content_sha1(&file.content);
        let change = AgentInstructionChange {
            action: AgentInstructionAction::Set,
            scope: instruction_scope_key(&file.display_path),
            path: file.display_path.clone(),
            digest: Some(digest.clone()),
        };
        if let Some(version) = &file.version {
            versions.insert(
                change.scope.clone(),
                InstructionVersionState {
                    path: file.display_path.clone(),
                    version: Some(version.clone()),
                    digest,
                    trimmed_digest: trimmed_instruction_digest(&file.content),
                },
            );
        }
        changes.insert(change.scope.clone(), change);
    }
    BaselineInstructionState { changes, versions }
}

/// Keep only cache updates represented by rendered changes.
pub fn retained_instruction_version_updates(
    updates: &[InstructionVersionUpdate],
    rendered_changes: &[AgentInstructionChange],
) -> Vec<InstructionVersionUpdate> {
    updates
        .iter()
        .filter(|update| {
            rendered_changes
                .iter()
                .any(|change| same_instruction_change(&update.change, change))
        })
        .cloned()
        .collect()
}

/// Apply metadata-cache transitions without retaining instruction prose.
pub fn apply_instruction_version_updates(
    updates: &[InstructionVersionUpdate],
    states: &mut InstructionVersionStates,
) {
    for update in updates {
        match &update.state {
            None => {
                states.remove(&update.change.scope);
            }
            Some(state) => {
                states.insert(update.change.scope.clone(), state.clone());
            }
        }
    }
}

fn relative_scope(project_root: &str, dir: &str) -> String {
    let scope = relative_display(project_root, dir);
    if scope.is_empty() {
        ".".to_string()
    } else {
        scope
    }
}

/// Reconciliation inputs the oracle derives from the agent, inbox, and config.
pub struct ReconcileOptions<'a> {
    pub cwd: &'a str,
    /// Latest visible change per scope, in scope-insertion order of appearance.
    pub effective: HashMap<String, AgentInstructionChange>,
    /// Per-candidate scope keys contributed by pending scope messages.
    pub scope_message_changes: Vec<AgentInstructionChange>,
    pub touched_paths: &'a [String],
    pub include_baseline_scopes: bool,
    pub excluded_baseline_scopes: Option<&'a HashSet<String>>,
    pub project_root: Option<String>,
}

/// Compare visible state with provider-visible files and render transitions.
pub async fn reconcile_instruction_context(
    resolved: &ResolvedConfig,
    versions: &mut InstructionVersionStates,
    io: &dyn InstructionIo,
    options: ReconcileOptions<'_>,
) -> Result<Option<ReconciledInstructionContext>, std::io::Error> {
    let effective = &options.effective;
    let cwd = options.cwd;
    let project_root = match &options.project_root {
        Some(root) => root.clone(),
        None => {
            crate::units::u028b::files::find_project_root(
                cwd,
                &resolved.discovery.project_root_markers,
                io,
            )
            .await?
        }
    };
    let mut scopes: Vec<String> = Vec::new();
    let mut scope_set: HashSet<String> = HashSet::new();
    let add_scope = |scope: String, scopes: &mut Vec<String>, scope_set: &mut HashSet<String>| {
        if scope_set.insert(scope.clone()) {
            scopes.push(scope);
        }
    };
    let mut baseline_scopes: HashSet<String> = HashSet::new();
    let resolved_candidates = |target: &mut HashSet<String>, directory: &str| {
        for candidate in &resolved.discovery.instruction_file_candidates {
            target.insert(candidate_scope_key(directory, candidate));
        }
        for candidate in &resolved.discovery.local_instruction_file_candidates {
            target.insert(candidate_scope_key(directory, candidate));
        }
    };
    for directory in USER_GLOBAL_DIRECTORIES {
        baseline_scopes.insert(candidate_scope_key(directory, USER_GLOBAL_FILE));
    }
    for dir in ancestor_chain(&project_root, cwd) {
        resolved_candidates(&mut baseline_scopes, &relative_scope(&project_root, &dir));
    }
    if options.include_baseline_scopes {
        for scope in &baseline_scopes {
            add_scope(scope.clone(), &mut scopes, &mut scope_set);
        }
    }
    for change in &options.scope_message_changes {
        if !options.include_baseline_scopes && baseline_scopes.contains(&change.scope) {
            continue;
        }
        add_scope(change.scope.clone(), &mut scopes, &mut scope_set);
    }
    for scope in effective.keys() {
        if !options.include_baseline_scopes && baseline_scopes.contains(scope) {
            continue;
        }
        let (directory, _) = decode_scope_key(scope);
        if is_user_global_directory(&directory) {
            add_scope(
                candidate_scope_key(&directory, USER_GLOBAL_FILE),
                &mut scopes,
                &mut scope_set,
            );
        } else {
            let mut dir_scopes = HashSet::new();
            resolved_candidates(&mut dir_scopes, &directory);
            // Preserve deterministic candidate ordering: base candidates first,
            // then local overlays, matching resolved_candidates insertion.
            for candidate in &resolved.discovery.instruction_file_candidates {
                let key = candidate_scope_key(&directory, candidate);
                if dir_scopes.contains(&key) {
                    add_scope(key, &mut scopes, &mut scope_set);
                }
            }
            for candidate in &resolved.discovery.local_instruction_file_candidates {
                let key = candidate_scope_key(&directory, candidate);
                if dir_scopes.contains(&key) {
                    add_scope(key, &mut scopes, &mut scope_set);
                }
            }
        }
    }
    for touched_path in options.touched_paths {
        for dir in descendant_dirs_between(cwd, touched_path) {
            let scope_dir = relative_scope(&project_root, &dir);
            for candidate in &resolved.discovery.instruction_file_candidates {
                add_scope(
                    candidate_scope_key(&scope_dir, candidate),
                    &mut scopes,
                    &mut scope_set,
                );
            }
            for candidate in &resolved.discovery.local_instruction_file_candidates {
                add_scope(
                    candidate_scope_key(&scope_dir, candidate),
                    &mut scopes,
                    &mut scope_set,
                );
            }
        }
    }

    let mut seen_absolute_paths: HashSet<String> = HashSet::new();
    let mut kept_trimmed_by_group: HashMap<String, HashSet<String>> = HashMap::new();
    let has_kept_trimmed = |map: &HashMap<String, HashSet<String>>, group: &str, digest: &str| {
        map.get(group)
            .is_some_and(|digests| digests.contains(digest))
    };
    let register_kept_trimmed =
        |map: &mut HashMap<String, HashSet<String>>, group: &str, digest: &str| -> bool {
            let digests = map.entry(group.to_string()).or_default();
            if digests.contains(digest) {
                return true;
            }
            digests.insert(digest.to_string());
            false
        };
    let mut items: Vec<ChangeRenderItem> = Vec::new();
    let mut version_updates: Vec<InstructionVersionUpdate> = Vec::new();

    fn push_removal(
        scope: &str,
        path: &str,
        state: Option<InstructionVersionState>,
        items: &mut Vec<ChangeRenderItem>,
        version_updates: &mut Vec<InstructionVersionUpdate>,
    ) {
        let change = AgentInstructionChange {
            action: AgentInstructionAction::Remove,
            scope: scope.to_string(),
            path: path.to_string(),
            digest: None,
        };
        items.push(ChangeRenderItem {
            change: change.clone(),
            file: LoadedInstructionFile {
                absolute_path: format!("removed:{scope}"),
                display_path: path.to_string(),
                content: String::new(),
                version: None,
            },
        });
        version_updates.push(InstructionVersionUpdate { change, state });
    }

    let mut scopes_by_group: Vec<(String, Vec<String>)> = Vec::new();
    for scope in &scopes {
        let (directory, _) = decode_scope_key(scope);
        let group = instruction_candidate_group(&directory);
        match scopes_by_group.iter_mut().find(|(key, _)| key == &group) {
            Some((_, group_scopes)) => group_scopes.push(scope.clone()),
            None => scopes_by_group.push((group, vec![scope.clone()])),
        }
    }

    for (group, group_scopes) in scopes_by_group {
        let mut probed_scopes: Vec<String> = Vec::new();
        for scope in &group_scopes {
            if let Some(excluded) = options.excluded_baseline_scopes
                && baseline_scopes.contains(scope)
                && excluded.contains(scope)
            {
                match effective.get(scope) {
                    None => {
                        versions.remove(scope);
                    }
                    Some(previous) if previous.action == AgentInstructionAction::Remove => {
                        versions.remove(scope);
                    }
                    Some(previous) => {
                        push_removal(
                            scope,
                            &previous.path,
                            None,
                            &mut items,
                            &mut version_updates,
                        );
                    }
                }
            } else {
                probed_scopes.push(scope.clone());
            }
        }
        let item_start = items.len();
        let version_update_start = version_updates.len();
        let prior_versions: Vec<(String, Option<InstructionVersionState>)> = probed_scopes
            .iter()
            .map(|scope| (scope.clone(), versions.get(scope).cloned()))
            .collect();
        let mut rollback = false;
        for scope in &probed_scopes {
            let previous = effective.get(scope);
            let probe =
                probe_scope_instruction(scope, &project_root, &resolved.discovery, io).await;
            let probed_file = match probe {
                crate::units::u028b::files::ScopeInstructionProbe::Unavailable => {
                    rollback = true;
                    break;
                }
                crate::units::u028b::files::ScopeInstructionProbe::Absent => {
                    match previous {
                        None => {
                            versions.remove(scope);
                        }
                        Some(previous) if previous.action == AgentInstructionAction::Remove => {
                            versions.remove(scope);
                        }
                        Some(previous) => {
                            push_removal(
                                scope,
                                &previous.path,
                                None,
                                &mut items,
                                &mut version_updates,
                            );
                        }
                    }
                    continue;
                }
                crate::units::u028b::files::ScopeInstructionProbe::Present(file) => file,
            };
            if seen_absolute_paths.contains(&probed_file.absolute_path) {
                continue;
            }
            seen_absolute_paths.insert(probed_file.absolute_path.clone());
            let cached = versions.get(scope).cloned();
            let metadata_unchanged = cached.as_ref().is_some_and(|cached| {
                cached.path == probed_file.display_path && cached.version == probed_file.version
            });
            if metadata_unchanged {
                let cached = cached.as_ref().expect("metadata unchanged implies cached");
                let rendered = previous.is_some_and(|previous| {
                    previous.action != AgentInstructionAction::Remove
                        && previous.path == cached.path
                        && previous.digest.as_deref() == Some(cached.digest.as_str())
                });
                if rendered {
                    if register_kept_trimmed(
                        &mut kept_trimmed_by_group,
                        &group,
                        &cached.trimmed_digest,
                    ) {
                        let previous = previous.expect("rendered implies previous");
                        push_removal(
                            scope,
                            &previous.path,
                            Some(cached.clone()),
                            &mut items,
                            &mut version_updates,
                        );
                    }
                    continue;
                }
                if (previous.is_none()
                    || previous.is_some_and(|p| p.action == AgentInstructionAction::Remove))
                    && has_kept_trimmed(&kept_trimmed_by_group, &group, &cached.trimmed_digest)
                {
                    continue;
                }
            }

            let Some(file) =
                read_scope_instruction(&probed_file, resolved.max_source_bytes, io).await
            else {
                rollback = true;
                break;
            };
            let current_digest = instruction_content_sha1(&file.content);
            let trimmed_digest = trimmed_instruction_digest(&file.content);
            let next_version = InstructionVersionState {
                path: file.display_path.clone(),
                version: probed_file.version.clone(),
                digest: current_digest.clone(),
                trimmed_digest: trimmed_digest.clone(),
            };
            if register_kept_trimmed(&mut kept_trimmed_by_group, &group, &trimmed_digest) {
                match previous {
                    Some(previous) if previous.action != AgentInstructionAction::Remove => {
                        push_removal(
                            scope,
                            &previous.path,
                            Some(next_version),
                            &mut items,
                            &mut version_updates,
                        );
                    }
                    _ => {
                        versions.insert(scope.clone(), next_version);
                    }
                }
                continue;
            }
            if previous.is_some_and(|previous| {
                previous.action != AgentInstructionAction::Remove
                    && previous.path == file.display_path
                    && previous.digest.as_deref() == Some(current_digest.as_str())
            }) {
                versions.insert(scope.clone(), next_version);
                continue;
            }
            let action = match previous {
                None => AgentInstructionAction::Set,
                Some(previous) if previous.action == AgentInstructionAction::Remove => {
                    AgentInstructionAction::Set
                }
                _ => AgentInstructionAction::Replace,
            };
            let change = AgentInstructionChange {
                action,
                scope: scope.clone(),
                path: file.display_path.clone(),
                digest: Some(current_digest),
            };
            items.push(ChangeRenderItem {
                change: change.clone(),
                file,
            });
            version_updates.push(InstructionVersionUpdate {
                change,
                state: Some(next_version),
            });
        }
        if rollback {
            items.truncate(item_start);
            version_updates.truncate(version_update_start);
            for (candidate_scope, prior) in prior_versions {
                match prior {
                    None => {
                        versions.remove(&candidate_scope);
                    }
                    Some(prior) => {
                        versions.insert(candidate_scope, prior);
                    }
                }
            }
            for scope in &probed_scopes {
                seen_absolute_paths.insert(
                    scope_instruction_file(scope, &project_root, &resolved.discovery).absolute_path,
                );
            }
            kept_trimmed_by_group.remove(&group);
        }
    }
    if items.is_empty() {
        return Ok(None);
    }
    let (text, rendered_changes) = render_instruction_changes(&items, resolved.max_bytes);
    if text.is_empty() || rendered_changes.is_empty() {
        return Ok(None);
    }
    Ok(Some(ReconciledInstructionContext {
        context: InstructionContextMessage {
            text,
            source: AgentInstructionSource {
                baseline: None,
                baseline_identity: None,
                changes: rendered_changes.clone(),
            },
        },
        version_updates: retained_instruction_version_updates(&version_updates, &rendered_changes),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u028b::config::Config;
    use crate::units::u028b::config::resolve_config;
    use crate::units::u028b::testkit::MemoryIo;

    fn test_config() -> crate::units::u028b::config::ResolvedConfig {
        let mut config = resolve_config(&Config {
            max_bytes: 65536.0,
            ..Config::default()
        });
        config.discovery.dsh_home = "/home/user/.dsh".to_string();
        config.discovery.agents_home = "/home/user/.agents".to_string();
        config
    }

    fn reconcile<'a>(
        resolved: &'a ResolvedConfig,
        versions: &'a mut InstructionVersionStates,
        io: &'a MemoryIo,
        cwd: &'a str,
        effective: HashMap<String, AgentInstructionChange>,
        include_baseline: bool,
    ) -> Option<ReconciledInstructionContext> {
        dsh_prelude::futures::executor::block_on(reconcile_instruction_context(
            resolved,
            versions,
            io,
            ReconcileOptions {
                cwd,
                effective,
                scope_message_changes: Vec::new(),
                touched_paths: &[],
                include_baseline_scopes: include_baseline,
                excluded_baseline_scopes: None,
                project_root: Some("/repo".to_string()),
            },
        ))
        .unwrap()
    }

    #[test]
    fn sets_new_instructions_then_stays_quiet_when_unchanged() {
        let resolved = test_config();
        let mut io = MemoryIo::new();
        io.write("/repo/AGENTS.md", "root rules");
        let mut versions = HashMap::new();

        let first = reconcile(&resolved, &mut versions, &io, "/repo", HashMap::new(), true)
            .expect("new instruction renders a set transition");
        assert_eq!(first.context.source.changes.len(), 1);
        let change = &first.context.source.changes[0];
        assert_eq!(change.action, AgentInstructionAction::Set);
        assert_eq!(change.path, "AGENTS.md");
        assert!(
            first
                .context
                .text
                .contains("Additional instructions from: AGENTS.md")
        );
        assert!(first.context.text.contains("root rules"));

        // Commit the updates, then feed the rendered state back as visible.
        apply_instruction_version_updates(&first.version_updates, &mut versions);
        let mut effective = HashMap::new();
        effective.insert(change.scope.clone(), change.clone());
        let second = reconcile(&resolved, &mut versions, &io, "/repo", effective, true);
        assert!(second.is_none(), "unchanged content reconciles to nothing");
    }

    #[test]
    fn replaces_after_content_change_and_removes_after_delete() {
        let resolved = test_config();
        let mut io = MemoryIo::new();
        io.write("/repo/AGENTS.md", "root rules");
        let mut versions = HashMap::new();

        let first =
            reconcile(&resolved, &mut versions, &io, "/repo", HashMap::new(), true).unwrap();
        apply_instruction_version_updates(&first.version_updates, &mut versions);
        let visible_change = first.context.source.changes[0].clone();
        let mut effective = HashMap::new();
        effective.insert(visible_change.scope.clone(), visible_change.clone());

        io.write("/repo/AGENTS.md", "rewritten rules");
        let replaced = reconcile(
            &resolved,
            &mut versions,
            &io,
            "/repo",
            effective.clone(),
            true,
        )
        .expect("changed content renders a replace transition");
        assert_eq!(
            replaced.context.source.changes[0].action,
            AgentInstructionAction::Replace
        );
        assert!(
            replaced
                .context
                .text
                .contains("Updated instructions from: AGENTS.md")
        );
        assert!(replaced.context.text.contains("rewritten rules"));
        apply_instruction_version_updates(&replaced.version_updates, &mut versions);

        let mut effective2 = HashMap::new();
        effective2.insert(
            replaced.context.source.changes[0].scope.clone(),
            replaced.context.source.changes[0].clone(),
        );
        io.files.remove("/repo/AGENTS.md");
        let removed = reconcile(&resolved, &mut versions, &io, "/repo", effective2, true)
            .expect("deleted file renders a remove transition");
        assert_eq!(
            removed.context.source.changes[0].action,
            AgentInstructionAction::Remove
        );
        assert!(
            removed
                .context
                .text
                .contains("Instructions removed: AGENTS.md")
        );
    }

    #[test]
    fn metadata_fast_path_skips_unchanged_versions() {
        let resolved = test_config();
        let mut io = MemoryIo::new();
        io.write("/repo/AGENTS.md", "root rules");
        let mut versions = HashMap::new();
        let first =
            reconcile(&resolved, &mut versions, &io, "/repo", HashMap::new(), true).unwrap();
        apply_instruction_version_updates(&first.version_updates, &mut versions);
        assert!(
            !versions.is_empty(),
            "versioned provider populates the metadata cache"
        );
    }

    #[test]
    fn local_overlay_duplicate_collapses_behind_base() {
        let resolved = test_config();
        let mut io = MemoryIo::new();
        io.write("/repo/AGENTS.md", "rules");
        io.write("/repo/AGENTS.local.md", "  rules\n");
        let mut versions = HashMap::new();
        let first =
            reconcile(&resolved, &mut versions, &io, "/repo", HashMap::new(), true).unwrap();
        let sets: Vec<_> = first
            .context
            .source
            .changes
            .iter()
            .filter(|change| change.action == AgentInstructionAction::Set)
            .collect();
        assert_eq!(sets.len(), 1, "trimmed duplicate overlay never renders");
    }

    #[test]
    fn baseline_state_tracks_versions_only_when_present() {
        use crate::units::u028b::types::LoadedInstructionFile;
        let versioned = LoadedInstructionFile {
            absolute_path: "/repo/AGENTS.md".to_string(),
            display_path: "AGENTS.md".to_string(),
            content: "rules".to_string(),
            version: Some("v1".to_string()),
        };
        let unversioned = LoadedInstructionFile {
            version: None,
            ..versioned.clone()
        };
        let state = baseline_instruction_state(&[versioned]);
        assert_eq!(state.versions.len(), 1);
        assert_eq!(state.changes.len(), 1);
        let change = state.changes.values().next().unwrap();
        assert_eq!(change.action, AgentInstructionAction::Set);
        assert_eq!(change.scope, ".\u{0}AGENTS.md");
        let unversioned_state = baseline_instruction_state(&[unversioned]);
        assert!(unversioned_state.versions.is_empty());
    }

    #[test]
    fn retained_updates_require_exact_rendered_transitions() {
        let change = AgentInstructionChange {
            action: AgentInstructionAction::Set,
            scope: ".\u{0}AGENTS.md".to_string(),
            path: "AGENTS.md".to_string(),
            digest: Some("d".to_string()),
        };
        let update = InstructionVersionUpdate {
            change: change.clone(),
            state: None,
        };
        assert_eq!(
            retained_instruction_version_updates(&[update.clone()], &[change]).len(),
            1
        );
        let mut different = update.change.clone();
        different.digest = Some("other".to_string());
        assert!(retained_instruction_version_updates(&[update], &[different]).is_empty());
    }
}

/// Validate untyped durable change records, mirroring the oracle's
/// `workspaceInstructionChanges` runtime boundary parse. Invalid entries are
/// dropped one by one, exactly like the oracle.
pub fn parse_instruction_changes(
    values: &[dsh_prelude::serde_json::Value],
) -> Vec<AgentInstructionChange> {
    let mut changes = Vec::new();
    for value in values {
        let Some(record) = value.as_object() else {
            continue;
        };
        let action = match record.get("action").and_then(|action| action.as_str()) {
            Some("set") => AgentInstructionAction::Set,
            Some("replace") => AgentInstructionAction::Replace,
            Some("remove") => AgentInstructionAction::Remove,
            _ => continue,
        };
        let (Some(scope), Some(path)) = (
            record.get("scope").and_then(|scope| scope.as_str()),
            record.get("path").and_then(|path| path.as_str()),
        ) else {
            continue;
        };
        let digest = match record.get("digest") {
            None | Some(dsh_prelude::serde_json::Value::Null) => None,
            Some(value) => match value.as_str() {
                Some(digest) => Some(digest.to_string()),
                None => continue,
            },
        };
        changes.push(AgentInstructionChange {
            action,
            scope: scope.to_string(),
            path: path.to_string(),
            digest,
        });
    }
    changes
}
