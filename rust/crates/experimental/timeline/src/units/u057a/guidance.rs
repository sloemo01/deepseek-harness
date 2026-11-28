//! System-prompt planning guidance and Todo exclusion policy.
//!
//! Cordis' concrete agent, signal, and tool-registry types are cross-lane APIs. This
//! module keeps the exact prompt construction, turn-start state serialization, mask
//! eligibility, and guard denial policy here behind narrow storage/host facades; the
//! integration layer only supplies sessions, agent identity, and effect registration.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::policy::{Language, OutputLanguage, output_language, task_language_instruction};
use super::records::{AnnotationTarget, Priority, TaskStatus, TimelineView, Tree};
use super::tasks::{measure_all, priorities_of, prioritized_tasks};

// Keep the turn-start preview short; the model can query the full plan on demand.
pub const CONTEXT_ITEM_LIMIT: usize = 12;
pub const CONTEXT_NOTE_LIMIT: usize = 160;

pub const INSTRUCTIONS: &str = r##"## Task planning with Timeline

Before substantive multi-step work, reuse the goal's tree or start one with timeline_tree. Group work by deliverable and split large steps into checkable child tasks. Use timeline_tasks at meaningful checkpoints to update leaves and revise the tree as scope changes. Preserve completed work.

Before a final answer on planned work, save progress and call timeline_pull for that goal. Continue eligible work in scope and repeat the check. Recheck blocked dependencies once and record remaining blockers. Resume paused work only at the user's request.

Own the shared tree. Save tasks before delegating. Include "Timeline: tree=<id>; tasks=<ids>", scope, and completion criteria in assignments and reassignments. Relay relevant discussions and pause/continue requests. Save worker progress and blockers, verify results before marking tasks done, and save shared replies yourself. Save progress and yield when waiting for workers.

Interval reports run independently when enabled. Keep replies focused on the user's work."##;

pub const WORKER_INSTRUCTIONS: &str = r##"## Shared task planning
The manager owns the shared Timeline tree. At milestones, blockers, and completion, report the assigned tree/task IDs, verified results, and remaining work to your parent through normal agent messages. Ask for missing IDs at the first checkpoint. Follow the latest assignment and pause/continue requests at safe checkpoints. Send discussion findings to your parent for a saved reply. Pass the same references if you delegate further."##;

pub const STORAGE_UNAVAILABLE_TEXT: &str = "Timeline storage is unavailable. Continue ordinary work and report the error; preserve saved plans instead of creating replacements.";

const OPEN_ANNOTATION_SUFFIX: &str = "\nAddress open discussions at a safe checkpoint. Use timeline_read with annotation set to the ID if you need the full message or context. Save replies with timeline_reply. Apply pause or continue to the requested scope before confirming it.";

/// Narrow storage facade needed by guidance. It deliberately exposes only the two reads
/// used by `installGuidance` in the TypeScript oracle.
pub trait GuidanceStorage {
    fn available(&self, session_id: &str) -> bool;
    fn view(&self, session_id: &str) -> TimelineView;
}

/// Exact static planning section. A fixed output language appends the task-only rule.
pub fn planning_section_text(
    language: Language,
    ui_language: OutputLanguage,
    is_worker: bool,
) -> String {
    if is_worker {
        return WORKER_INSTRUCTIONS.to_owned();
    }
    match output_language(language, ui_language) {
        None => INSTRUCTIONS.to_owned(),
        Some(language) => format!("{INSTRUCTIONS}\n\n{}", task_language_instruction(language)),
    }
}

fn quote(text: &str) -> String {
    serde_json::to_string(text).expect("string serialization is infallible")
}

fn compact(value: &Value) -> String {
    serde_json::to_string(value).expect("JSON value serialization is infallible")
}

fn object(entries: Vec<(&'static str, String)>) -> String {
    let body = entries
        .into_iter()
        .map(|(key, value)| format!("{}:{value}", quote(key)))
        .collect::<Vec<_>>()
        .join(",");
    format!("{{{body}}}")
}

fn array(values: Vec<String>) -> String {
    format!("[{}]", values.join(","))
}

fn number(value: f64) -> String {
    // JSON.stringify emits integral finite doubles without a decimal suffix.
    if value == 0.0 {
        "0".to_owned()
    } else if value.is_finite() && value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 {
        format!("{value:.0}")
    } else {
        serde_json::to_string(&value).expect("finite task numbers serialize")
    }
}

/// JavaScript `String.prototype.slice` counts UTF-16 code units. Timeline notes are
/// user-controlled Unicode, so the preview must not split inside a surrogate pair.
fn js_slice(text: &str, end_units: usize) -> String {
    let mut units = 0;
    let mut end = text.len();
    for (index, ch) in text.char_indices() {
        let width = ch.len_utf16();
        if units + width > end_units {
            end = index;
            break;
        }
        units += width;
        if units == end_units {
            end = index + ch.len_utf8();
            break;
        }
    }
    text[..end].to_owned()
}

fn ordered_insert_set(values: &mut Vec<String>, seen: &mut HashSet<String>, value: &str) {
    if seen.insert(value.to_owned()) {
        values.push(value.to_owned());
    }
}

fn tree_context(tree: &Tree, active_tree: Option<&str>) -> String {
    let priorities = priorities_of(&tree.tasks);
    let parents: HashSet<&str> = tree
        .tasks
        .iter()
        .filter(|task| task.status != TaskStatus::Retired)
        .filter_map(|task| task.parent.as_deref())
        .collect();
    let mut unfinished: Vec<_> = tree
        .tasks
        .iter()
        .filter(|task| {
            !parents.contains(task.id.as_str())
                && !matches!(task.status, TaskStatus::Done | TaskStatus::Retired)
        })
        .collect();
    unfinished.sort_by(|a, b| {
        let left = priorities
            .get(&a.id)
            .and_then(|priority| *priority)
            .map_or("P4", Priority::as_str);
        let right = priorities
            .get(&b.id)
            .and_then(|priority| *priority)
            .map_or("P4", Priority::as_str);
        left.cmp(right)
    });
    let tasks = &unfinished[..unfinished.len().min(CONTEXT_ITEM_LIMIT)];
    let by_id: HashMap<&str, _> = tree
        .tasks
        .iter()
        .map(|task| (task.id.as_str(), task))
        .collect();
    let mut group_order = vec![];
    let mut group_seen = HashSet::new();
    for task in tasks {
        let mut parent = task.parent.clone();
        while let Some(id) = parent {
            if group_seen.contains(&id) || group_order.len() >= CONTEXT_ITEM_LIMIT {
                break;
            }
            ordered_insert_set(&mut group_order, &mut group_seen, &id);
            parent = by_id.get(id.as_str()).and_then(|task| task.parent.clone());
        }
    }

    let root_status = measure_all(&tree.tasks, false)
        .get(&None)
        .map_or(TaskStatus::Pending, |measure| measure.status);
    let mut entries = vec![
        ("id", quote(&tree.id)),
        ("title", quote(&tree.title)),
        ("status", quote(root_status.as_str())),
    ];
    if !unfinished.is_empty() {
        entries.push(("unfinished", unfinished.len().to_string()));
    }
    if Some(tree.id.as_str()) == active_tree {
        if !group_order.is_empty() {
            let groups = tree
                .tasks
                .iter()
                .filter(|task| group_seen.contains(&task.id))
                .map(|task| {
                    let mut entries = vec![("id", quote(&task.id))];
                    if let Some(parent) = &task.parent {
                        entries.push(("parent", quote(parent)));
                    }
                    entries.push(("title", quote(&task.title)));
                    object(entries)
                })
                .collect();
            entries.push(("groups", array(groups)));
        }
        let rows = tasks
            .iter()
            .map(|task| {
                let mut entries = vec![("id", quote(&task.id))];
                if let Some(parent) = &task.parent {
                    entries.push(("parent", quote(parent)));
                }
                entries.push(("title", quote(&task.title)));
                entries.push(("status", quote(task.status.as_str())));
                if task.done != [0.0, 1.0] {
                    entries.push((
                        "done",
                        format!("[{},{}]", number(task.done[0]), number(task.done[1])),
                    ));
                }
                if !task.note.is_empty() {
                    entries.push(("note", quote(&js_slice(&task.note, CONTEXT_NOTE_LIMIT))));
                }
                if let Some(Some(priority)) = priorities.get(&task.id) {
                    entries.push(("priority", quote(priority.as_str())));
                }
                object(entries)
            })
            .collect();
        entries.push(("tasks", array(rows)));
    }
    object(entries)
}

fn annotation_target_json(target: &AnnotationTarget) -> String {
    compact(&serde_json::to_value(target).expect("annotation target serialization"))
}

/// Serialize the exact compact JSON preview embedded in the turn-start system context.
/// The object builder preserves the TypeScript object-literal key order; that order is
/// model-visible text and therefore part of the behavior contract.
pub fn timeline_context_json(view: &TimelineView) -> String {
    let trees = view
        .trees
        .iter()
        .map(|tree| tree_context(tree, view.active_tree_id.as_deref()))
        .collect::<Vec<_>>();
    let open_annotations: Vec<_> = view
        .annotations
        .iter()
        .filter(|annotation| {
            annotation.reply.is_none()
                && annotation
                    .control
                    .as_ref()
                    .is_none_or(|control| control.outcome.is_none())
        })
        .collect();
    let tree_pairs: Vec<(String, Vec<_>)> = view
        .trees
        .iter()
        .map(|tree| (tree.id.clone(), tree.tasks.clone()))
        .collect();
    let priorities = prioritized_tasks(&tree_pairs, CONTEXT_ITEM_LIMIT);
    let mut entries = vec![
        (
            "selectedTree",
            view.active_tree_id
                .as_deref()
                .map_or("null".to_owned(), quote),
        ),
        ("trees", array(trees)),
    ];
    if !priorities.is_empty() {
        entries.push((
            "priorities",
            compact(&serde_json::to_value(priorities).expect("priority serialization")),
        ));
    }
    if !open_annotations.is_empty() {
        let rows = open_annotations
            .iter()
            .take(CONTEXT_ITEM_LIMIT)
            .map(|annotation| {
                let mut entries = vec![
                    ("id", quote(&annotation.id)),
                    ("target", annotation_target_json(&annotation.target)),
                ];
                if let Some(control) = &annotation.control {
                    entries.push((
                        "requestedAction",
                        quote(match control.action {
                            super::records::ControlAction::Pause => "pause",
                            super::records::ControlAction::Resume => "resume",
                        }),
                    ));
                }
                object(entries)
            })
            .collect();
        entries.push(("openAnnotations", array(rows)));
    }
    object(entries)
}

/// Build the complete `timeline:state` turn-start text for a manager agent.
pub fn timeline_turn_context(view: &TimelineView) -> String {
    let open_count = view
        .annotations
        .iter()
        .filter(|annotation| {
            annotation.reply.is_none()
                && annotation
                    .control
                    .as_ref()
                    .is_none_or(|control| control.outcome.is_none())
        })
        .count();
    if view.trees.is_empty() && open_count == 0 {
        String::new()
    } else {
        let mut text = format!(
            "Current Timeline plan (turn-start state, not a new request): {}",
            timeline_context_json(view)
        );
        if open_count != 0 {
            text.push_str(OPEN_ANNOTATION_SUFFIX);
        }
        text
    }
}

/// Resolve the state text for one agent after the host adapter has resolved worker
/// identity. `delegation_context` is invoked only for workers, matching the oracle's
/// lazy branch behavior. Turn-signal memoization is owned by the host adapter because
/// Rust has no `WeakMap<AbortSignal, string>` equivalent without the core Session API.
pub fn timeline_agent_context(
    storage: &dyn GuidanceStorage,
    session_id: &str,
    is_worker: bool,
    delegation_context: impl FnOnce() -> String,
) -> String {
    if is_worker {
        return delegation_context();
    }
    if !storage.available(session_id) {
        return STORAGE_UNAVAILABLE_TEXT.to_owned();
    }
    timeline_turn_context(&storage.view(session_id))
}

/// Eligibility predicate for the inherited Todo mask. The host adapter performs the
/// actual `restrict({deny:["todo_write"]})` effect and owns its disposal.
pub fn should_mask_todo(
    allow_todo: bool,
    owns_agent: bool,
    storage_available: bool,
    agent_has_todo: bool,
    inherited_parent_has_todo: bool,
) -> bool {
    !allow_todo && owns_agent && storage_available && agent_has_todo && inherited_parent_has_todo
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoGuardInput {
    pub name: String,
    pub allow_todo: bool,
    pub has_agent: bool,
    pub owns_agent: bool,
    pub storage_available: bool,
    pub is_worker: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoGuardOutcome {
    pub reason: &'static str,
    pub info_name: &'static str,
    pub info_code: &'static str,
}

/// Exact stale-call denial for Todo. Returning `None` permits ordinary guard evaluation
/// to continue, just as the TypeScript guard returns `undefined`.
pub fn todo_guard_decision(input: &TodoGuardInput) -> Option<TodoGuardOutcome> {
    if input.name != "todo_write"
        || input.allow_todo
        || !input.has_agent
        || !input.owns_agent
        || !input.storage_available
    {
        return None;
    }
    Some(TodoGuardOutcome {
        reason: if input.is_worker {
            "The delegating agent owns the shared task tree. Report progress and blockers to your parent."
        } else {
            "Timeline replaces Todo. Use timeline_tree and timeline_tasks."
        },
        info_name: "TimelineError",
        info_code: "TIMELINE_TOOL_UNAVAILABLE",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u057a::records::{
        Annotation, AnnotationReply, ControlAction, ControlDelivery, ControlOutcome,
        ControlOutcomeStatus, ControlState, Task, TaskMode,
    };

    fn task(id: &str, parent: Option<&str>, status: TaskStatus) -> Task {
        Task {
            id: id.into(),
            parent: parent.map(str::to_owned),
            title: format!("title {id}"),
            description: String::new(),
            status,
            done: [0.0, 1.0],
            time_share: 1.0,
            remaining: None,
            mode: TaskMode::Serial,
            note: String::new(),
            details: String::new(),
            priority: None,
            created_at: 0.0,
            updated_at: 0.0,
            history: vec![],
        }
    }

    #[test]
    fn planning_section_exact_text() {
        assert_eq!(
            planning_section_text(Language::Chat, OutputLanguage::En, false),
            INSTRUCTIONS
        );
        assert_eq!(
            planning_section_text(Language::Chat, OutputLanguage::En, true),
            WORKER_INSTRUCTIONS
        );
        assert!(planning_section_text(Language::Ui, OutputLanguage::ZhCn, false)
            .ends_with("in 简体中文. Follow the user's language instructions for all other work and conversation."));
    }

    #[test]
    fn turn_context_is_empty_without_plan_or_open_notes() {
        assert_eq!(timeline_turn_context(&TimelineView::default()), "");
    }

    #[test]
    fn turn_context_contains_compact_ordered_plan() {
        let mut tree = Tree {
            id: "tree-1".into(),
            title: "Ship it".into(),
            description: String::new(),
            tasks: vec![
                task("root", None, TaskStatus::Active),
                task("leaf", Some("root"), TaskStatus::Active),
            ],
            created_at: 0.0,
            last_task_update: None,
        };
        tree.tasks[1].priority = Some(Priority::P1);
        let view = TimelineView {
            trees: vec![tree],
            active_tree_id: Some("tree-1".into()),
            ..TimelineView::default()
        };
        let text = timeline_turn_context(&view);
        assert!(text.starts_with("Current Timeline plan (turn-start state, not a new request): {\"selectedTree\":\"tree-1\",\"trees\":[{"));
        assert!(text.contains("\"id\":\"leaf\",\"parent\":\"root\",\"title\":\"title leaf\",\"status\":\"active\",\"priority\":\"P1\""));
    }

    #[test]
    fn open_annotation_adds_exact_suffix_and_requested_action() {
        let annotation = Annotation {
            id: "note-0123456789abcdef".into(),
            target: AnnotationTarget::Tree {
                tree: "tree-1".into(),
            },
            text: "pause this".into(),
            created_at: 1.0,
            reply: None,
            control: Some(ControlState {
                action: ControlAction::Pause,
                delivery: ControlDelivery::Sending,
                outcome: None,
            }),
        };
        let view = TimelineView {
            annotations: vec![annotation],
            ..TimelineView::default()
        };
        let text = timeline_turn_context(&view);
        assert!(text.contains("\"openAnnotations\":[{\"id\":\"note-0123456789abcdef\",\"target\":{\"kind\":\"tree\",\"tree\":\"tree-1\"},\"requestedAction\":\"pause\"}]"));
        assert!(text.ends_with(OPEN_ANNOTATION_SUFFIX));
    }

    #[test]
    fn answered_or_replied_notes_are_not_open() {
        let annotation = Annotation {
            id: "note-0123456789abcdef".into(),
            target: AnnotationTarget::Tree {
                tree: "tree-1".into(),
            },
            text: "done?".into(),
            created_at: 1.0,
            reply: Some(AnnotationReply {
                text: "yes".into(),
                created_at: 2.0,
            }),
            control: Some(ControlState {
                action: ControlAction::Resume,
                delivery: ControlDelivery::Accepted,
                outcome: Some(ControlOutcome {
                    status: ControlOutcomeStatus::Answered,
                    at: 2.0,
                }),
            }),
        };
        assert_eq!(
            timeline_turn_context(&TimelineView {
                annotations: vec![annotation],
                ..TimelineView::default()
            }),
            ""
        );
    }

    #[test]
    fn todo_guard_exact_copy() {
        let input = TodoGuardInput {
            name: "todo_write".into(),
            allow_todo: false,
            has_agent: true,
            owns_agent: true,
            storage_available: true,
            is_worker: false,
        };
        let denial = todo_guard_decision(&input).expect("denied");
        assert_eq!(
            denial.reason,
            "Timeline replaces Todo. Use timeline_tree and timeline_tasks."
        );
        assert_eq!(denial.info_code, "TIMELINE_TOOL_UNAVAILABLE");
        assert!(
            todo_guard_decision(&TodoGuardInput {
                is_worker: true,
                ..input
            })
            .expect("worker denied")
            .reason
            .starts_with("The delegating agent")
        );
    }
}

use std::sync::Arc;

use super::config::LiveConfig;

/// Host-normalized agent facts needed for Todo mask reconciliation. IDs are opaque;
/// ownership is still evaluated through the `OwnsAgent` closure supplied at install time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuidanceAgentInfo {
    pub id: String,
    pub session_id: String,
    pub has_todo_write: bool,
    pub inherited_parent_has_todo_write: bool,
}

/// Mask mutations the host adapter must apply through `tools.restrict` disposers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TodoMaskReconciliation {
    pub mask: Vec<String>,
    pub unmask: Vec<String>,
}

/// Runtime state and exact business rules behind `installGuidance`.
///
/// Cross-lane facade contract: the host adapter owns Cordis effect registration, keeps
/// disposers for IDs in `mask`, releases disposers for IDs in `unmask`, forwards
/// `agent/created`, `tools/change`, `loader/volatile-update`, and `agent/disposed` to
/// `refresh_masks`/`agent_disposed`, and passes a stable turn/signal key to
/// `context_for_turn`. This type owns snapshot memoization, mask eligibility,
/// reentrancy, disposal, prompt selection, and guard policy so the adapter stays thin.
pub struct GuidanceController {
    config: LiveConfig,
    storage: Arc<dyn GuidanceStorage>,
    owns_agent: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    masked: HashSet<String>,
    snapshots: HashMap<u64, String>,
    refreshing: bool,
    disposed: bool,
}

impl GuidanceController {
    pub fn planning_text(&self, is_worker: bool) -> String {
        planning_section_text(self.config.language(), self.config.ui_language(), is_worker)
    }

    /// Resolve and memoize one turn-start context. A repeated turn key returns the same
    /// snapshot, matching `WeakMap<AbortSignal,string>` behavior in the oracle.
    pub fn context_for_turn(
        &mut self,
        turn_key: u64,
        session_id: &str,
        is_worker: bool,
        delegation_context: impl FnOnce() -> String,
    ) -> String {
        if let Some(saved) = self.snapshots.get(&turn_key) {
            return saved.clone();
        }
        let text = timeline_agent_context(
            self.storage.as_ref(),
            session_id,
            is_worker,
            delegation_context,
        );
        self.snapshots.insert(turn_key, text.clone());
        text
    }

    /// Reconcile current masks after agent, tools, volatile-config, or storage changes.
    /// Reentrant refreshes are dropped exactly as in the TypeScript closure.
    pub fn refresh_masks(&mut self, agents: &[GuidanceAgentInfo]) -> TodoMaskReconciliation {
        if self.refreshing || self.disposed {
            return TodoMaskReconciliation::default();
        }
        self.refreshing = true;
        let mut result = TodoMaskReconciliation::default();
        if self.config.allow_todo() {
            result.unmask = self.masked.iter().cloned().collect();
            self.masked.clear();
            self.refreshing = false;
            return result;
        }
        let known: HashSet<&str> = agents.iter().map(|agent| agent.id.as_str()).collect();
        let currently_masked: Vec<String> = self.masked.iter().cloned().collect();
        for id in currently_masked {
            let still = agents
                .iter()
                .find(|agent| agent.id == id)
                .is_some_and(|agent| {
                    (self.owns_agent)(&agent.id) && self.storage.available(&agent.session_id)
                });
            if !still || !known.contains(id.as_str()) {
                self.masked.remove(&id);
                result.unmask.push(id);
            }
        }
        for agent in agents {
            let eligible = should_mask_todo(
                self.config.allow_todo(),
                (self.owns_agent)(&agent.id),
                self.storage.available(&agent.session_id),
                agent.has_todo_write,
                agent.inherited_parent_has_todo_write,
            );
            if eligible && self.masked.insert(agent.id.clone()) {
                result.mask.push(agent.id.clone());
            }
        }
        self.refreshing = false;
        result
    }

    /// Release the disposed agent's mask without scanning or refreshing other agents.
    pub fn agent_disposed(&mut self, agent_id: &str) -> TodoMaskReconciliation {
        if self.masked.remove(agent_id) {
            TodoMaskReconciliation {
                mask: vec![],
                unmask: vec![agent_id.to_owned()],
            }
        } else {
            TodoMaskReconciliation::default()
        }
    }

    /// Dispose installation state. The host adapter releases all returned masks and
    /// unregisters its prompt/context/guard callbacks through its own effect disposer.
    pub fn dispose(&mut self) -> TodoMaskReconciliation {
        self.disposed = true;
        let unmask = self.masked.iter().cloned().collect();
        self.masked.clear();
        self.snapshots.clear();
        TodoMaskReconciliation {
            mask: vec![],
            unmask,
        }
    }
}

/// Construct the guidance controller after Timeline's session storage and planning-tool
/// ownership predicate are available. See `GuidanceController` for the host facade's
/// registration obligations; keeping them explicit prevents reimplementing Cordis here.
pub fn install_guidance(
    config: LiveConfig,
    storage: Arc<dyn GuidanceStorage>,
    owns_agent: impl Fn(&str) -> bool + Send + Sync + 'static,
) -> GuidanceController {
    GuidanceController {
        config,
        storage,
        owns_agent: Arc::new(owns_agent),
        masked: HashSet::new(),
        snapshots: HashMap::new(),
        refreshing: false,
        disposed: false,
    }
}
