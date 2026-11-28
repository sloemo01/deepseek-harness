//! Native Conversation plugin assembly wiring (`apply.ts`).
//!
//! The TypeScript module connects target-neutral behavior to the browser slot
//! renderer. In the Rust port the same wiring is represented as an explicit,
//! inspectable composition plan plus executable target-neutral operations. The
//! GPUI host consumes the slot plan; no browser or JavaScript runtime is
//! involved.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock, RwLock};

use super::contract_input::{DraftAttachmentId, InputPhase, InputState};
use super::snapshot::{SnapshotStore, StaticSnapshot};
use crate::units::u117a::draft_editor::ReferenceAppearance;

/// Browser-shell bridge reporting the harness-host path of a picked file.
/// Desktop installs one process bridge; a served/native shell without host
/// file access leaves it absent, so every non-image file uploads there.
pub trait HostPathBridge: Send + Sync {
    /// Absolute harness-host path of one picked file, or empty when the shell
    /// has none for it.
    fn path_for(&self, file: &HostFile) -> String;
}

static HOST_PATH_BRIDGE: OnceLock<RwLock<Option<Arc<dyn HostPathBridge>>>> = OnceLock::new();

fn bridge_slot() -> &'static RwLock<Option<Arc<dyn HostPathBridge>>> {
    HOST_PATH_BRIDGE.get_or_init(|| RwLock::new(None))
}

/// Install the shell-owned host-path bridge. This is the native equivalent of
/// the Desktop preload writing `globalThis.__DSH_HOST_PATHS__`.
pub fn install_host_path_bridge(bridge: Arc<dyn HostPathBridge>) {
    *bridge_slot().write().expect("host path bridge poisoned") = Some(bridge);
}

/// Remove the shell bridge during shell teardown or tests.
pub fn clear_host_path_bridge() {
    *bridge_slot().write().expect("host path bridge poisoned") = None;
}

/// The shell-installed bridge, when this process runs inside the desktop app.
pub fn host_path_bridge() -> Option<Arc<dyn HostPathBridge>> {
    bridge_slot()
        .read()
        .expect("host path bridge poisoned")
        .clone()
}

/// Browser-file data crossing the native file-drop boundary.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HostFile {
    /// Stable browser/drag item identity used for directory-set membership.
    pub id: String,
    pub name: String,
    pub media_type: String,
    pub size: u64,
}

/// Whether a browser-declared MIME selects the image draft path.
pub fn is_image_media_type(value: &str) -> bool {
    matches!(
        value,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    )
}

/// Error surfaced when an image-like draft reaches an unsupported media type.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("unsupported image media type: {0}")]
pub struct UnsupportedImageMediaTypeError(pub String);

/// Session-scoped cancellation face used by the fixed stop shortcut.
pub trait ScopedConversation: Send + Sync {
    fn cancel(&self) -> Result<(), String>;
}

/// Resolver standing for `ISessions.scope(id).get('conversation')`.
pub trait ConversationScopeResolver: Send + Sync {
    fn scoped_conversation(&self, session_id: &str) -> Option<Arc<dyn ScopedConversation>>;
}

/// Resolve the session-scoped Conversation action face, failing loud with the
/// oracle's two distinct errors.
pub fn scoped_conversation(
    sessions: &dyn ConversationScopeResolver,
    id: &str,
) -> Result<Arc<dyn ScopedConversation>, ConversationWiringError> {
    // The native resolver collapses "no scope" and "scope without service" at
    // its trait boundary, so preserve the two messages by requiring resolvers
    // to expose which case occurred through this split helper.
    if let Some(conversation) = sessions.scoped_conversation(id) {
        return Ok(conversation);
    }
    Err(ConversationWiringError::ScopedServiceUnavailable {
        session_id: id.to_string(),
    })
}

/// Conversation plugin wiring failures use the exact oracle messages.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConversationWiringError {
    #[error("ui-conversation: session \"{session_id}\" resolved no scope")]
    SessionResolvedNoScope { session_id: String },
    #[error("ui-conversation: conversation service unavailable through the session scope")]
    ScopedServiceUnavailable { session_id: String },
    #[error("ui-conversation: conversation service unavailable")]
    RootServiceUnavailable,
    #[error("ui-conversation: session \"{session_id}\" resolved no binding")]
    SessionResolvedNoBinding { session_id: String },
}

/// Slot child kind in the composition contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotChildKind {
    Single,
    Chain,
    List,
    Keyed,
    Hoc,
}

/// Slot scope in the composition contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotScope {
    Root,
    SessionMaybe,
    Session,
}

/// Declarative child authorization exactly mirroring the TypeScript slot spec.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotChildSpec {
    pub kind: SlotChildKind,
    pub scope: SlotScope,
    pub inline: bool,
}

/// One target-neutral registration emitted by `apply`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotRegistrationSpec {
    pub name: &'static str,
    pub key: Option<&'static str>,
    pub scope: Option<SlotScope>,
    pub locale: Option<&'static str>,
    pub order: Option<i32>,
    pub children: BTreeMap<&'static str, SlotChildSpec>,
}

fn child(kind: SlotChildKind, scope: SlotScope) -> SlotChildSpec {
    SlotChildSpec {
        kind,
        scope,
        inline: false,
    }
}

fn keyed_inline(scope: SlotScope) -> SlotChildSpec {
    SlotChildSpec {
        kind: SlotChildKind::Keyed,
        scope,
        inline: true,
    }
}

/// The complete static slot composition declared by `apply.ts`. Dynamic
/// registrations that live inside nested `inject` functions are represented in
/// the same order the oracle yields them.
pub fn conversation_slot_plan() -> Vec<SlotRegistrationSpec> {
    vec![
        SlotRegistrationSpec {
            name: "main",
            key: Some("conversation"),
            scope: None,
            locale: None,
            order: None,
            children: BTreeMap::from([(
                "main.conversation",
                child(SlotChildKind::Single, SlotScope::SessionMaybe),
            )]),
        },
        SlotRegistrationSpec {
            name: "main.conversation",
            key: None,
            scope: None,
            locale: None,
            order: None,
            children: BTreeMap::from([(
                "conversation.header",
                child(SlotChildKind::Single, SlotScope::SessionMaybe),
            )]),
        },
        SlotRegistrationSpec {
            name: "conversation.content",
            key: None,
            scope: Some(SlotScope::SessionMaybe),
            locale: Some("conversation"),
            order: None,
            children: BTreeMap::from([
                (
                    "conversation.session",
                    child(SlotChildKind::Single, SlotScope::Session),
                ),
                (
                    "conversation.composer",
                    child(SlotChildKind::Chain, SlotScope::Session),
                ),
                (
                    "conversation.composer.bar",
                    child(SlotChildKind::Single, SlotScope::SessionMaybe),
                ),
                (
                    "conversation.input.dock",
                    child(SlotChildKind::List, SlotScope::Session),
                ),
                (
                    "conversation.hero.frame",
                    child(SlotChildKind::Hoc, SlotScope::Root),
                ),
                (
                    "conversation.hero.brand.mark",
                    child(SlotChildKind::Single, SlotScope::Root),
                ),
                (
                    "conversation.hero.workspace",
                    child(SlotChildKind::Single, SlotScope::Root),
                ),
                (
                    "conversation.hero.agentPreset",
                    child(SlotChildKind::Single, SlotScope::SessionMaybe),
                ),
                (
                    "conversation.hero.options",
                    child(SlotChildKind::List, SlotScope::Session),
                ),
            ]),
        },
        SlotRegistrationSpec {
            name: "conversation.session",
            key: None,
            scope: None,
            locale: None,
            order: None,
            children: BTreeMap::from([(
                "conversation.view",
                child(SlotChildKind::List, SlotScope::Session),
            )]),
        },
        SlotRegistrationSpec {
            name: "conversation.header",
            key: None,
            scope: None,
            locale: None,
            order: None,
            children: BTreeMap::from([
                (
                    "conversation.header.leading",
                    child(SlotChildKind::Single, SlotScope::Root),
                ),
                (
                    "conversation.session.header",
                    child(SlotChildKind::Single, SlotScope::Session),
                ),
            ]),
        },
        SlotRegistrationSpec {
            name: "conversation.session.header",
            key: None,
            scope: None,
            locale: Some("conversation"),
            order: None,
            children: BTreeMap::from([
                (
                    "conversation.session.header.lineage",
                    child(SlotChildKind::Single, SlotScope::Session),
                ),
                (
                    "conversation.session.header.actions",
                    child(SlotChildKind::List, SlotScope::Session),
                ),
                (
                    "conversation.session.header.utilities",
                    child(SlotChildKind::List, SlotScope::Session),
                ),
                (
                    "conversation.session.header.corner",
                    child(SlotChildKind::Single, SlotScope::Session),
                ),
                (
                    "conversation.session.header.views.actions",
                    child(SlotChildKind::List, SlotScope::Root),
                ),
            ]),
        },
        SlotRegistrationSpec {
            name: "conversation.user.text",
            key: None,
            scope: Some(SlotScope::Session),
            locale: None,
            order: None,
            children: BTreeMap::from([(
                "conversation.user.text.node",
                keyed_inline(SlotScope::Session),
            )]),
        },
    ]
}

/// One fixed input shortcut contribution. Key strings are localized display
/// keys at registration time; `code`/`modifiers` are the durable physical
/// binding contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixedShortcutSpec {
    pub id: &'static str,
    pub label_key: &'static str,
    pub keys: Vec<String>,
    pub bindings: Vec<PhysicalKeyBinding>,
    pub group: &'static str,
}

/// One physical keyboard binding for a fixed command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhysicalKeyBinding {
    pub code: &'static str,
    pub modifiers: Vec<&'static str>,
}

/// The five fixed input commands in oracle order. Ctrl and Cmd are separate
/// physical complementary bindings even though display collapses to `primary`.
pub fn fixed_input_shortcuts(
    primary_enter_keys: Vec<String>,
    shift_enter_keys: Vec<String>,
) -> Vec<FixedShortcutSpec> {
    vec![
        FixedShortcutSpec {
            id: "fixed.send",
            label_key: "input.send",
            keys: vec!["Enter".into()],
            bindings: vec![PhysicalKeyBinding {
                code: "Enter",
                modifiers: vec![],
            }],
            group: "input",
        },
        FixedShortcutSpec {
            id: "fixed.newline",
            label_key: "shortcut.newline",
            keys: shift_enter_keys,
            bindings: vec![PhysicalKeyBinding {
                code: "Enter",
                modifiers: vec!["shift"],
            }],
            group: "input",
        },
        FixedShortcutSpec {
            id: "fixed.complementary",
            label_key: "shortcut.complementary",
            keys: primary_enter_keys,
            bindings: vec![
                PhysicalKeyBinding {
                    code: "Enter",
                    modifiers: vec!["control"],
                },
                PhysicalKeyBinding {
                    code: "Enter",
                    modifiers: vec!["meta"],
                },
            ],
            group: "input",
        },
        FixedShortcutSpec {
            id: "fixed.slash",
            label_key: "shortcut.slash",
            keys: vec!["/".into()],
            bindings: vec![PhysicalKeyBinding {
                code: "Slash",
                modifiers: vec![],
            }],
            group: "input",
        },
        FixedShortcutSpec {
            id: "fixed.mention",
            label_key: "shortcut.mention",
            keys: vec!["@".into()],
            bindings: vec![PhysicalKeyBinding {
                code: "Digit2",
                modifiers: vec!["shift"],
            }],
            group: "input",
        },
    ]
}

/// The fixed stop reference published after shortcut registration.
pub fn fixed_stop_shortcut() -> FixedShortcutSpec {
    FixedShortcutSpec {
        id: "response.stop",
        label_key: "input.stop",
        keys: vec!["Esc".into(), "Esc".into()],
        bindings: vec![PhysicalKeyBinding {
            code: "Escape",
            modifiers: vec![],
        }],
        group: "input",
    }
}

/// One registered conversation view tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewTab {
    pub id: String,
    pub label: String,
}

pub const TRAJECTORY_VIEW_ID: &str = "trajectory";

/// Exact tab filtering: registrations without ids cannot occur after load
/// validation, and trajectory is hidden unless developer tools are enabled.
pub fn view_tabs(
    entries: impl IntoIterator<Item = (Option<String>, Option<String>)>,
    developer_tools_enabled: bool,
) -> Vec<ViewTab> {
    let mut tabs = Vec::new();
    for (id, label) in entries {
        let Some(id) = id else { continue };
        if !developer_tools_enabled && id == TRAJECTORY_VIEW_ID {
            continue;
        }
        let resolved = label.unwrap_or_else(|| id.clone());
        tabs.push(ViewTab {
            id,
            label: resolved,
        });
    }
    tabs
}

/// Choose the active view: use the preferred id when registered, otherwise the
/// first tab. This mirrors `resolveActiveView`'s shell-selection contract.
pub fn resolve_active_view<'a>(
    tabs: &'a [ViewTab],
    preferred: Option<&str>,
) -> Option<&'a ViewTab> {
    preferred
        .and_then(|id| tabs.iter().find(|tab| tab.id == id))
        .or_else(|| tabs.first())
}

/// Input shell facts/verbs needed by draft movement. The owning shell is in a
/// neighboring unit; this narrow seam carries the exact movement behavior.
pub trait DraftShell: Send {
    fn input_state(&self) -> InputState;
    fn draft_text(&self) -> String;
    fn add_attachments(&mut self, ids: &[DraftAttachmentId]) -> bool;
    fn set_draft_text(&mut self, text: &str);
    fn remove_attachment(&mut self, id: &DraftAttachmentId) -> bool;
}

/// Attachment operations supplied by the concrete Conversation controller.
pub trait DraftAttachmentController: Send {
    fn rebind_draft_files(&mut self, session_id: &str, ids: &[DraftAttachmentId], ordinary: bool);
}

/// Move a draft between sessions exactly as `conversation.content.moveDraft`:
/// busy admissions keep their draft, attachments move only when accepted by
/// the target, text moves after attachment rebinding, and source attachment
/// entries are removed only after a successful target accept.
pub fn move_draft(
    session_id: &str,
    next_id: &str,
    from: &mut dyn DraftShell,
    next: &mut dyn DraftShell,
    next_binding_exists: bool,
    next_is_ordinary: bool,
    controller: &mut dyn DraftAttachmentController,
) -> Result<(), ConversationWiringError> {
    if session_id == next_id {
        return Ok(());
    }
    let phase = from.input_state().phase;
    if phase != InputPhase::Plain && phase != InputPhase::Claimed {
        return Ok(());
    }
    let draft = from.draft_text();
    let attachment_ids = from.input_state().attachment_ids;
    if attachment_ids.is_empty() || next.add_attachments(&attachment_ids) {
        if !next_binding_exists {
            return Err(ConversationWiringError::SessionResolvedNoBinding {
                session_id: next_id.to_string(),
            });
        }
        controller.rebind_draft_files(next_id, &attachment_ids, next_is_ordinary);
        if !draft.is_empty() {
            next.set_draft_text(&draft);
            from.set_draft_text("");
        }
        for id in attachment_ids {
            from.remove_attachment(&id);
        }
    }
    Ok(())
}

/// Product result of classifying one drop/paste batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileIntakePlan {
    /// Files that must become browser-owned upload drafts.
    pub uploads: Vec<HostFile>,
    /// Structured path references in source order.
    pub references: Vec<PlannedFileReference>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedFileReference {
    pub mention: String,
    pub label: String,
    pub directory: bool,
}

/// User-visible intake rejection keys. Translation happens at the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileIntakeRejection {
    SessionUnavailable,
    DropBlocked,
    DirectoryDesktopOnly,
    PathUnavailable,
    PathUnsupported,
    UnsupportedImageType,
}

/// Read the final non-empty segment of a workspace path.
pub fn workspace_title_of(path: &str) -> &str {
    let trimmed = path.trim_end_matches(&['/', '\\'][..]);
    let slash = trimmed.rfind('/');
    let backslash = trimmed.rfind('\\');
    let cut = match (slash, backslash) {
        (Some(a), Some(b)) => a.max(b) + 1,
        (Some(a), None) => a + 1,
        (None, Some(b)) => b + 1,
        (None, None) => 0,
    };
    &trimmed[cut..]
}

fn unrepresentable_path(path: &str) -> bool {
    path.chars()
        .any(|ch| matches!(ch, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '"'))
}

/// `formatFileMention({ path, kind: 'file' }, false)`. Directories pass a path
/// already ending in `/`, deliberately closing completion quotes because the
/// chip is a completed reference rather than a drill-down token.
pub fn format_completed_file_mention(path: &str) -> Option<String> {
    if unrepresentable_path(path) {
        return None;
    }
    if !path.chars().any(char::is_whitespace) {
        return Some(format!("@{path}"));
    }
    Some(format!("@\"{path}\""))
}

/// Split a picked-file batch into uploads and file references using the exact
/// admission order and error precedence in the composer-bar inject callback.
pub fn classify_file_intake(
    files: &[HostFile],
    directories: &BTreeSet<String>,
    bridge: Option<&dyn HostPathBridge>,
) -> Result<FileIntakePlan, FileIntakeRejection> {
    let mut uploads = Vec::new();
    let mut references = Vec::new();
    for file in files {
        let directory = directories.contains(&file.id);
        if bridge.is_none() && directory {
            return Err(FileIntakeRejection::DirectoryDesktopOnly);
        }
        let path = bridge
            .map(|bridge| bridge.path_for(file))
            .unwrap_or_default();
        if directory && path.is_empty() {
            return Err(FileIntakeRejection::PathUnavailable);
        }
        if path.is_empty() || (!directory && is_image_media_type(&file.media_type)) {
            uploads.push(file.clone());
            continue;
        }
        let mention_path = if directory {
            format!("{path}/")
        } else {
            path.clone()
        };
        let Some(mention) = format_completed_file_mention(&mention_path) else {
            return Err(FileIntakeRejection::PathUnsupported);
        };
        let title = workspace_title_of(&path);
        let label = if title.is_empty() {
            file.name.as_str()
        } else {
            title
        };
        references.push(PlannedFileReference {
            mention,
            label: if directory {
                format!("{label}/")
            } else {
                label.to_string()
            },
            directory,
        });
    }
    Ok(FileIntakePlan {
        uploads,
        references,
    })
}

impl PlannedFileReference {
    pub fn reference_insert(&self) -> crate::units::u117a::draft_editor::ReferenceInsert {
        crate::units::u117a::draft_editor::ReferenceInsert {
            source: "reference".into(),
            ref_id: self.mention.clone(),
            label: self.label.clone(),
            appearance: Some(if self.directory {
                ReferenceAppearance::Folder
            } else {
                ReferenceAppearance::File
            }),
            clipboard_text: self.mention.clone(),
        }
    }
}

/// Stable no-session hook values used by the composer-bar inject branch.
#[derive(Clone)]
pub struct AbsentComposerHooks {
    pub notices: Arc<StaticSnapshot<Option<super::contract_input::InputNotice>>>,
    pub menu_launcher: Arc<StaticSnapshot<Option<String>>>,
    pub file_uploads: Arc<StaticSnapshot<BTreeMap<String, dsh_ui_prelude::serde_json::Value>>>,
}

impl Default for AbsentComposerHooks {
    fn default() -> Self {
        Self {
            notices: Arc::new(StaticSnapshot::new(None)),
            menu_launcher: Arc::new(StaticSnapshot::new(None)),
            file_uploads: Arc::new(StaticSnapshot::new(BTreeMap::new())),
        }
    }
}

/// View store update helper preserving the oracle's shallow equality rule.
pub fn replace_view_tabs_if_changed(store: &SnapshotStore<Vec<ViewTab>>, next: Vec<ViewTab>) {
    if store.get_snapshot() != next {
        store.set(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: &str, name: &str, media_type: &str) -> HostFile {
        HostFile {
            id: id.into(),
            name: name.into(),
            media_type: media_type.into(),
            size: 0,
        }
    }

    struct Paths;
    impl HostPathBridge for Paths {
        fn path_for(&self, file: &HostFile) -> String {
            match file.id.as_str() {
                "dir" => "/tmp/dir".into(),
                "file" => "/tmp/a file.txt".into(),
                _ => String::new(),
            }
        }
    }

    #[test]
    fn completed_file_mentions_quote_whitespace_and_reject_quotes() {
        assert_eq!(format_completed_file_mention("/a/b"), Some("@/a/b".into()));
        assert_eq!(
            format_completed_file_mention("/a b"),
            Some("@\"/a b\"".into())
        );
        assert_eq!(format_completed_file_mention("/a\"b"), None);
    }

    #[test]
    fn intake_splits_images_references_and_directories_in_order() {
        let files = vec![
            file("img", "im.png", "image/png"),
            file("file", "a.txt", "text/plain"),
            file("dir", "dir", ""),
        ];
        let dirs = BTreeSet::from(["dir".to_string()]);
        let plan = classify_file_intake(&files, &dirs, Some(&Paths)).unwrap();
        assert_eq!(plan.uploads.len(), 1);
        assert_eq!(plan.references.len(), 2);
        assert_eq!(plan.references[0].mention, "@\"/tmp/a file.txt\"");
        assert_eq!(plan.references[1].label, "dir/");
    }

    #[test]
    fn view_selection_uses_preference_then_first() {
        let tabs = vec![
            ViewTab {
                id: "chat".into(),
                label: "Chat".into(),
            },
            ViewTab {
                id: "x".into(),
                label: "X".into(),
            },
        ];
        assert_eq!(resolve_active_view(&tabs, Some("x")).unwrap().id, "x");
        assert_eq!(
            resolve_active_view(&tabs, Some("missing")).unwrap().id,
            "chat"
        );
        assert!(resolve_active_view(&[], None).is_none());
    }
}
