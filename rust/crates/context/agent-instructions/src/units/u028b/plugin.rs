//! Plugin composition logic ported from `packages/context/agent-instructions/src/index.ts`.
//!
//! The oracle wires this logic into Cordis lifecycle events (`agent/pre-step`,
//! `tools/result`, `session/event`) and the session inbox. Those substrates are
//! owned by other migration units, so the composition here is exact but
//! substrate-independent: every input the oracle reads off the agent, session,
//! or inbox is an explicit parameter, and every inbox mutation is returned as
//! a decision the integration layer applies.

use std::collections::{HashMap, HashSet};

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u028b::config::{ResolvedConfig, workspace_baseline_identity};
use crate::units::u028b::digest::trimmed_instruction_digest;
use crate::units::u028b::files::{
    InstructionIo, LoadOptions, find_project_root, load_baseline_instruction_set,
};
use crate::units::u028b::render::{
    instruction_candidate_group, instruction_scope_key, scope_for_display_path,
};
use crate::units::u028b::state::{
    AgentInstructionSource, InstructionVersionStates, ReconcileOptions,
    apply_instruction_version_updates, baseline_instruction_state, reconcile_instruction_context,
    visible_instruction_changes,
};
use crate::units::u028b::types::AgentInstructionAction;

/// One model-facing text part of an instruction user message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct InstructionTextPart {
    pub text: String,
}

/// The instruction user-message payload the oracle constructs through `createUserMessage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct InstructionUserMessage {
    /// Ordered content parts; this plugin only ever produces text parts.
    pub content: Vec<InstructionTextPart>,
    pub source: AgentInstructionSource,
}

fn message_from_text(text: &str, source: AgentInstructionSource) -> InstructionUserMessage {
    InstructionUserMessage {
        content: vec![InstructionTextPart {
            text: text.to_string(),
        }],
        source,
    }
}

/// Construct the baseline message the oracle builds through `agentInstructionsMessage`.
pub fn agent_instructions_message(text: &str) -> InstructionUserMessage {
    message_from_text(
        text,
        AgentInstructionSource {
            baseline: None,
            baseline_identity: None,
            changes: Vec::new(),
        },
    )
}

/// Deep equality of content and source, the oracle's `sameContextPayload`.
pub fn same_context_payload(left: &InstructionUserMessage, right: &InstructionUserMessage) -> bool {
    left == right
}

/// Locate the visible baseline source exactly like the oracle: claimed
/// authority messages in reverse first, then durable surface events in reverse.
/// Both inputs carry only the agent-instruction sources in forward order.
pub fn visible_baseline_source<'a>(
    authority_messages: impl IntoIterator<Item = &'a AgentInstructionSource>,
    surface_event_sources: impl IntoIterator<Item = &'a AgentInstructionSource>,
) -> Option<AgentInstructionSource> {
    let authority: Vec<&AgentInstructionSource> = authority_messages.into_iter().collect();
    for source in authority.iter().rev() {
        if source.baseline == Some(true) {
            return Some((*source).clone());
        }
    }
    let surface: Vec<&AgentInstructionSource> = surface_event_sources.into_iter().collect();
    for source in surface.iter().rev() {
        if source.baseline == Some(true) {
            return Some((*source).clone());
        }
    }
    None
}

/// File-touching tool names from the oracle.
pub const FILE_TOUCH_TOOL_NAMES: [&str; 3] = ["read", "write", "edit"];

/// Extract the trimmed `file_path` argument of a file-touching tool execution.
pub fn file_path_from_execution(
    tool_name: &str,
    arguments: Option<&dsh_prelude::serde_json::Map<String, dsh_prelude::serde_json::Value>>,
) -> Option<String> {
    if !FILE_TOUCH_TOOL_NAMES.contains(&tool_name) {
        return None;
    }
    let arguments = arguments?;
    let value = arguments.get("file_path")?;
    let file_path = value.as_str()?.trim();
    if file_path.is_empty() {
        return None;
    }
    Some(file_path.to_string())
}

/// Per-session baseline preparation facts retained between compose passes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselinePreparation {
    pub identity: String,
    pub excluded_scopes: HashSet<String>,
}

/// The outcome of one compose pass, mirroring the oracle's `compose`.
pub struct ComposeOutcome {
    /// The desired next-step instruction message, or `None` when nothing should be supplied.
    pub desired: Option<InstructionUserMessage>,
    /// Preparation facts to store for the session when the oracle would update them.
    pub next_preparation: Option<BaselinePreparation>,
}

/// Inputs the oracle reads off the agent, session, and working-directory service.
pub struct ComposeInputs<'a> {
    /// Absolute session working directory (`ctx.workingDirectory.ensure`).
    pub cwd: &'a str,
    /// Claimed authority instruction sources in claim order.
    pub claimed_sources: &'a [AgentInstructionSource],
    /// Durable surface instruction sources in surface order; the oracle reads
    /// these off `agent.session.surface` before the claimed authority messages.
    pub surface_sources: &'a [AgentInstructionSource],
    /// Pending next-step instruction messages in inbox order.
    pub pending: &'a [InstructionUserMessage],
    /// Visible baseline source as computed by [`visible_baseline_source`].
    pub visible_baseline: Option<&'a AgentInstructionSource>,
    /// Preparation facts retained for this session, when any.
    pub preparation: Option<&'a BaselinePreparation>,
    /// File paths touched by completed tool executions in this projection.
    pub touched_paths: &'a [String],
    /// Optional pre-computed project root; recomputed when absent, like the oracle.
    pub project_root: Option<String>,
}

/// Compose the desired workspace instruction context, exactly mirroring the
/// oracle's baseline-and-reconciliation pipeline. `versions` is the
/// session-keyed metadata cache the caller owns per session.
pub async fn compose_instruction_context(
    resolved: &ResolvedConfig,
    io: Option<&dyn InstructionIo>,
    versions: &mut InstructionVersionStates,
    inputs: ComposeInputs<'_>,
) -> Result<ComposeOutcome, std::io::Error> {
    let empty = ComposeOutcome {
        desired: None,
        next_preparation: None,
    };
    if resolved.max_bytes <= 0.0 || !resolved.max_bytes.is_finite() {
        return Ok(empty);
    }
    let Some(io) = io else {
        return Ok(empty);
    };
    let mut content: Vec<InstructionTextPart> = Vec::new();
    let mut changes: Vec<crate::units::u028b::types::AgentInstructionChange> = Vec::new();
    let mut desired_baseline = false;
    let cwd = inputs.cwd;
    let project_root = match &inputs.project_root {
        Some(root) => root.clone(),
        None => find_project_root(cwd, &resolved.discovery.project_root_markers, io).await?,
    };
    let identity = workspace_baseline_identity(resolved, cwd, &project_root);
    if inputs.touched_paths.is_empty()
        && !inputs.pending.is_empty()
        && inputs
            .preparation
            .is_some_and(|prepared| prepared.identity == identity)
    {
        return Ok(ComposeOutcome {
            desired: Some(inputs.pending[0].clone()),
            next_preparation: None,
        });
    }
    let visible_baseline = inputs.visible_baseline;
    let baseline_present = visible_baseline.is_some();
    let keep_visible_baseline = visible_baseline
        .is_some_and(|source| source.baseline_identity.as_deref() == Some(identity.as_str()));
    let prepared = inputs.preparation;
    let mut excluded_baseline_scopes: Option<HashSet<String>> = if keep_visible_baseline
        && prepared.is_some_and(|prepared| prepared.identity == identity)
    {
        prepared.map(|prepared| prepared.excluded_scopes.clone())
    } else {
        None
    };
    let mut next_preparation: Option<BaselinePreparation> = None;
    let mut authority_sources: Vec<AgentInstructionSource> = inputs.claimed_sources.to_vec();
    if !baseline_present || !keep_visible_baseline || excluded_baseline_scopes.is_none() {
        let replace_previous_baseline = baseline_present && !keep_visible_baseline;
        let instructions = load_baseline_instruction_set(
            &LoadOptions {
                discover: crate::units::u028b::files::DiscoverOptions {
                    cwd: cwd.to_string(),
                    dsh_home: Some(resolved.discovery.dsh_home.clone()),
                    agents_home: Some(resolved.discovery.agents_home.clone()),
                    project_root_markers: Some(resolved.discovery.project_root_markers.clone()),
                    instruction_file_candidates: Some(
                        resolved.discovery.instruction_file_candidates.clone(),
                    ),
                    local_instruction_file_candidates: Some(
                        resolved.discovery.local_instruction_file_candidates.clone(),
                    ),
                    project_root: Some(project_root.clone()),
                },
                max_bytes: resolved.max_bytes,
                max_source_bytes: Some(resolved.max_source_bytes),
                replace_previous_baseline: Some(replace_previous_baseline),
            },
            io,
        )
        .await?;
        let baseline = baseline_instruction_state(
            &instructions
                .as_ref()
                .map(|set| set.included.clone())
                .unwrap_or_default(),
        );
        let observed_baseline = baseline_instruction_state(
            &instructions
                .as_ref()
                .map(|set| set.observed.clone())
                .unwrap_or_default(),
        );
        let mut included_digests_by_group: HashMap<String, HashSet<String>> = HashMap::new();
        for file in instructions
            .as_ref()
            .map(|set| set.included.clone())
            .unwrap_or_default()
        {
            let group = instruction_candidate_group(&scope_for_display_path(&file.display_path));
            included_digests_by_group
                .entry(group)
                .or_default()
                .insert(trimmed_instruction_digest(&file.content));
        }
        // A duplicate inherits its winner's budget omission. Only duplicates of
        // represented content remain eligible for promotion during reconciliation.
        let mut excluded_scopes: HashSet<String> =
            observed_baseline.changes.keys().cloned().collect();
        for scope in baseline.changes.keys() {
            excluded_scopes.remove(scope);
        }
        for file in instructions
            .as_ref()
            .map(|set| set.deduped.clone())
            .unwrap_or_default()
        {
            let group = instruction_candidate_group(&scope_for_display_path(&file.display_path));
            if included_digests_by_group
                .get(&group)
                .is_some_and(|digests| digests.contains(&trimmed_instruction_digest(&file.content)))
            {
                excluded_scopes.remove(&instruction_scope_key(&file.display_path));
            }
        }
        next_preparation = Some(BaselinePreparation {
            identity: identity.clone(),
            excluded_scopes: excluded_scopes.clone(),
        });
        excluded_baseline_scopes = Some(excluded_scopes);
        for (scope, state) in &baseline.versions {
            versions.insert(scope.clone(), state.clone());
        }
        let rendered_text = instructions.as_ref().map(|set| set.rendered.text.clone());
        if !keep_visible_baseline
            && let Some(text) = rendered_text
            && !text.is_empty()
        {
            content.push(InstructionTextPart { text: text.clone() });
            let replacement_scopes: HashSet<&String> = baseline.changes.keys().collect();
            let mut baseline_changes: Vec<crate::units::u028b::types::AgentInstructionChange> =
                Vec::new();
            if replace_previous_baseline && let Some(visible) = visible_baseline {
                for change in &visible.changes {
                    if change.action != AgentInstructionAction::Remove
                        && !replacement_scopes.contains(&change.scope)
                    {
                        baseline_changes.push(crate::units::u028b::types::AgentInstructionChange {
                            action: AgentInstructionAction::Remove,
                            scope: change.scope.clone(),
                            path: change.path.clone(),
                            digest: None,
                        });
                    }
                }
            }
            baseline_changes.extend(baseline.changes.values().cloned());
            changes.extend(baseline_changes.iter().cloned());
            authority_sources.push(AgentInstructionSource {
                baseline: Some(true),
                baseline_identity: Some(identity.clone()),
                changes: baseline_changes,
            });
            desired_baseline = true;
        }
    }
    let scope_message_changes: Vec<crate::units::u028b::types::AgentInstructionChange> = inputs
        .pending
        .iter()
        .flat_map(|message| message.source.changes.clone())
        .collect();
    // The oracle folds durable surface events first, then authority messages.
    let effective = visible_instruction_changes(
        inputs
            .surface_sources
            .iter()
            .chain(authority_sources.iter()),
    );
    let update = reconcile_instruction_context(
        resolved,
        versions,
        io,
        ReconcileOptions {
            cwd,
            effective,
            scope_message_changes,
            touched_paths: inputs.touched_paths,
            include_baseline_scopes: keep_visible_baseline,
            excluded_baseline_scopes: if keep_visible_baseline {
                excluded_baseline_scopes.as_ref()
            } else {
                None
            },
            project_root: Some(project_root),
        },
    )
    .await?;
    if let Some(update) = update {
        content.push(InstructionTextPart {
            text: update.context.text.clone(),
        });
        changes.extend(update.context.source.changes.clone());
        apply_instruction_version_updates(&update.version_updates, versions);
    }
    if content.is_empty() {
        return Ok(ComposeOutcome {
            desired: None,
            next_preparation,
        });
    }
    Ok(ComposeOutcome {
        desired: Some(InstructionUserMessage {
            content,
            source: AgentInstructionSource {
                baseline: if desired_baseline { Some(true) } else { None },
                baseline_identity: if desired_baseline {
                    Some(identity)
                } else {
                    None
                },
                changes,
            },
        }),
        next_preparation,
    })
}

/// Inbox synchronization decision, mirroring the oracle's `syncInbox` control flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboxSync {
    /// Remove every pending instruction message (nothing desired, or already supplied).
    RemoveAllPending,
    /// Keep the pending message at this index; remove all others.
    KeepOnly(usize),
    /// No pending messages exist; prepend the desired message.
    PrependDesired,
    /// Replace the first pending message with the desired one; remove the rest.
    ReplaceFirstRemoveRest,
}

/// Decide how the next-step inbox must change, exactly the oracle's `syncInbox`
/// decision tree. `already_supplied` reports whether the desired payload is
/// already claimed or present on the durable surface.
pub fn sync_inbox_decision(
    pending: &[InstructionUserMessage],
    desired: Option<&InstructionUserMessage>,
    already_supplied: bool,
) -> InboxSync {
    if desired.is_none() || already_supplied {
        return InboxSync::RemoveAllPending;
    }
    let desired = desired.expect("desired checked above");
    if let Some(index) = pending
        .iter()
        .position(|message| same_context_payload(message, desired))
    {
        return InboxSync::KeepOnly(index);
    }
    if pending.is_empty() {
        InboxSync::PrependDesired
    } else {
        InboxSync::ReplaceFirstRemoveRest
    }
}

/// Whether the durable step is open, ported from the oracle's `stepIsOpen`.
pub fn step_is_open(
    open_turn_start_seq: Option<u64>,
    last_step_boundary: Option<(u64, StepBoundaryKind)>,
) -> bool {
    match (open_turn_start_seq, last_step_boundary) {
        (Some(turn_start), Some((seq, StepBoundaryKind::Start))) => seq > turn_start,
        _ => false,
    }
}

/// Step boundary kinds used by [`step_is_open`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepBoundaryKind {
    Start,
    End,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u028b::config::{Config, resolve_config};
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

    fn inputs<'a>() -> ComposeInputs<'a> {
        ComposeInputs {
            cwd: "/repo",
            claimed_sources: &[],
            surface_sources: &[],
            pending: &[],
            visible_baseline: None,
            preparation: None,
            touched_paths: &[],
            project_root: Some("/repo".to_string()),
        }
    }

    #[test]
    fn compose_emits_framed_baseline_then_nothing_when_prepared() {
        let resolved = test_config();
        let mut io = MemoryIo::new();
        io.write("/repo/AGENTS.md", "root rules");
        let mut versions = HashMap::new();
        let outcome = dsh_prelude::futures::executor::block_on(compose_instruction_context(
            &resolved,
            Some(&io),
            &mut versions,
            inputs(),
        ))
        .unwrap();
        let desired = outcome.desired.expect("first compose renders the baseline");
        assert_eq!(desired.source.baseline, Some(true));
        assert!(desired.source.baseline_identity.is_some());
        assert!(desired.content[0].text.contains("<system-reminder>"));
        assert!(desired.content[0].text.contains("root rules"));
        assert!(outcome.next_preparation.is_some());

        // A second compose with the same preparation and a pending message
        // reuses the pending entry, exactly like the oracle.
        let preparation = outcome.next_preparation.clone();
        let pending = vec![desired.clone()];
        let second_inputs = ComposeInputs {
            preparation: preparation.as_ref(),
            pending: &pending,
            ..inputs()
        };
        let second = dsh_prelude::futures::executor::block_on(compose_instruction_context(
            &resolved,
            Some(&io),
            &mut versions,
            second_inputs,
        ))
        .unwrap();
        assert_eq!(second.desired, Some(desired));
    }

    #[test]
    fn compose_disabled_without_provider_or_budget() {
        let resolved = test_config();
        let io = MemoryIo::new();
        let mut versions = HashMap::new();
        let outcome = dsh_prelude::futures::executor::block_on(compose_instruction_context(
            &resolved,
            None,
            &mut versions,
            inputs(),
        ))
        .unwrap();
        assert!(outcome.desired.is_none());

        let mut zero = test_config();
        zero.max_bytes = 0.0;
        let outcome = dsh_prelude::futures::executor::block_on(compose_instruction_context(
            &zero,
            Some(&io),
            &mut versions,
            inputs(),
        ))
        .unwrap();
        assert!(outcome.desired.is_none());
    }

    #[test]
    fn sync_inbox_decision_tree() {
        let desired = agent_instructions_message("text");
        assert_eq!(
            sync_inbox_decision(&[], None, false),
            InboxSync::RemoveAllPending
        );
        assert_eq!(
            sync_inbox_decision(&[], Some(&desired), true),
            InboxSync::RemoveAllPending
        );
        assert_eq!(
            sync_inbox_decision(&[], Some(&desired), false),
            InboxSync::PrependDesired
        );
        assert_eq!(
            sync_inbox_decision(std::slice::from_ref(&desired), Some(&desired), false),
            InboxSync::KeepOnly(0)
        );
        let other = agent_instructions_message("other");
        assert_eq!(
            sync_inbox_decision(std::slice::from_ref(&other), Some(&desired), false),
            InboxSync::ReplaceFirstRemoveRest
        );
    }

    #[test]
    fn file_path_extraction_matches_tool_names() {
        let mut args = dsh_prelude::serde_json::Map::new();
        args.insert(
            "file_path".to_string(),
            dsh_prelude::serde_json::Value::String("  /repo/AGENTS.md  ".to_string()),
        );
        assert_eq!(
            file_path_from_execution("read", Some(&args)),
            Some("/repo/AGENTS.md".to_string())
        );
        assert_eq!(file_path_from_execution("ls", Some(&args)), None);
        assert_eq!(file_path_from_execution("read", None), None);
        args.insert(
            "file_path".to_string(),
            dsh_prelude::serde_json::Value::String("   ".to_string()),
        );
        assert_eq!(file_path_from_execution("edit", Some(&args)), None);
    }

    #[test]
    fn visible_baseline_prefers_latest_authority_then_surface() {
        let baseline = AgentInstructionSource {
            baseline: Some(true),
            baseline_identity: Some("id".to_string()),
            changes: Vec::new(),
        };
        let delta = AgentInstructionSource {
            baseline: None,
            baseline_identity: None,
            changes: Vec::new(),
        };
        assert_eq!(
            visible_baseline_source([delta.clone(), baseline.clone()].iter(), [].iter()),
            Some(baseline.clone())
        );
        assert_eq!(
            visible_baseline_source([delta.clone()].iter(), [baseline.clone()].iter()),
            Some(baseline.clone())
        );
        assert_eq!(visible_baseline_source([delta].iter(), [].iter()), None);
    }

    #[test]
    fn step_open_requires_start_after_turn_start() {
        assert!(step_is_open(Some(3), Some((5, StepBoundaryKind::Start))));
        assert!(!step_is_open(Some(3), Some((2, StepBoundaryKind::Start))));
        assert!(!step_is_open(Some(3), Some((5, StepBoundaryKind::End))));
        assert!(!step_is_open(None, Some((5, StepBoundaryKind::Start))));
    }
}
