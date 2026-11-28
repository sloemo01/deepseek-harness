//! Native GPUI shell for DeepSeek Harness: AppFrame columns, sidebar, conversation and composer.

mod launch;
mod plugin_manager;
mod qr;
mod models_settings;
mod remote;
mod resilience;
mod settings_integrations;
mod shortcuts;
mod terminal;
mod workspace_files;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use async_trait::async_trait;
use dsh_api_session_controller::units::u003::{
    self as api, BeginSubmissionInput, ClientSessions, PromptMode, SessionReference, SessionTarget,
};
use dsh_api_session_controller::units::u010b::select_session_directory;
use dsh_api_terminal_controller::units::u004b::signal::CancelToken as TerminalCancelToken;
use dsh_api_terminal_controller::units::u004b::types::{
    TerminalParty as HostTerminalParty, TerminalProcessState as HostTerminalProcessState,
    TerminalSandboxMode as HostSandboxMode, TerminalShell as HostTerminalShell, WebTerminalInfo,
};
use dsh_api_terminal_controller::units::u004c::client::{ClientTerminals, TerminalOpenTab};
use dsh_api_terminal_controller::units::u004c::model::TerminalView;
use dsh_api_terminal_controller::units::u004c::roster::TerminalRosterWatch;
use dsh_api_workspace_controller::units::u005a::{
    self as workspace_api, ClientWorkspaceModel, WorkspaceListPhase,
};
use dsh_client_central_workflows::{
    CentralConversationEngine, CentralEvent, CentralWorkflowEffects, DefinitionRegistry,
    register_central_definitions,
};
use dsh_client_shortcuts::units::u144a::{
    ShortcutCommandId, ShortcutContext, ShortcutDispatch, ShortcutRegion, ShortcutSource,
    gesture_from_native_input,
};
use dsh_client_ui_account_notifications::units::u140a::{
    self as account_notifications, ABSENT_POLL_INTERVAL_MS, AccountNotificationBatch,
    AccountNotificationEvent, AccountNotificationId, NoticeStack, NoticeSubscription,
    NotificationClient, NotificationLifecycle, NotificationRemote, account_ui_changed,
    account_ui_refreshed, create_notification_client, locale_changed, notice_interaction,
    notification_plugin_disposed,
};
use dsh_client_remote_connection::units::u134a::{PairingDecision, PairingRequestsValue};
use dsh_client_remote_connection::units::u134c::{
    self as remote_connection, ConnectionNoticeModel, RemoteConnectionComposition,
    RemoteConnectionFailure, RemoteConnectionPhase, RemoteOutcome,
};
use dsh_client_store::units::u139b::ObservableSnapshot;
    ShortcutContext, ShortcutDispatch, ShortcutRegion, ShortcutSource, gesture_from_native_input,
};
use dsh_client_ui_action_cards::units::u142a::lookup as action_cards_copy;
use dsh_client_ui_agent_preset::units::u154a::{
    AgentPresetCopy, AgentPresetSeatView, AgentPresetSectionView, SeatActions, SectionActions,
    create_plugin_menu_item as agent_preset_create_plugin_menu_item,
    header_label as agent_preset_header_label,
};
use dsh_client_ui_agent_preset::units::u154b::{
    AGENT_PRESET_SETTINGS_NS, AgentPresetApplyOutcome, AgentPresetSeatController,
    AgentPresetSectionController, AgentPresetSettingsController, ConfigFormStatus,
    PresetFormSnapshot, SnapshotStore as AgentPresetSnapshotStore,
    seat_store::{AgentPresetStage, SeatSession, SharedStage},
};
use dsh_client_ui_chat::browser::{
    BrowserEvent, BrowserTranscriptAssembler, BrowserTranscriptRow, BrowserTranscriptSnapshot,
};
use dsh_client_ui_chat::units::u115a::settings::PerformanceUsageMode;
use dsh_client_ui_chat::units::u115a::stats_pills::{
    self as stats_pills, ComposerStatsOpen, SESSION_STATS_KEY, SessionStatsWireProjection,
    StatsPillDispatch, TOKEN_USAGE_KEY, TokenUsageWireProjection, WindowStats, activity_pill_model,
    apply_stats_pill_gesture, decode_session_stats, decode_token_usage,
    derive_stats_from_browser_rows, render_stats_pills, usage_pill_model,
};
use dsh_client_ui_chat::units::u115a::transcript::{Row, browser_rows_within, render_row};
use dsh_client_ui_chat::units::u116c::framework::{
    SessionEventLike as ChatSessionEventLike, SurfaceOp as ChatSurfaceOp,
};
use dsh_client_ui_chat::units::u120a::{
    builtin_composer_dock_entries, resolve_composer_dock_entries,
};
use dsh_client_ui_chat::units::u126a::turn_process_view::transcript_turn_status_rows;
use dsh_client_ui_chat::units::u115a::{
    ComposerStatsOpen, PerformanceUsageMode, StatPillModel, StatsPillDispatch, WindowStats,
    activity_pill_model, apply_stats_pill_gesture, derive_stats_from_conversation_nodes,
    render_stats_pills, session_stats_projection, token_usage_projection, usage_pill_model,
};
use dsh_client_ui_chat::units::u126a::{LIVE_RUN_CLOCK_INTERVAL_MS, render_running_status};
use dsh_client_ui_chat::units::u115a::compaction::{
    CompactionCancellation, CompactionEventRecord, CompactionEventsFailure,
    CompactionInteractionState, CompactionPreviewBackend, CompactionSessionAddress,
    SubagentSessionAddress, open_compaction_summary,
};
use dsh_client_ui_chat::units::u115a::transcript::{
    CompactionRowBinding, Row, browser_rows_within, render_row_with_compaction,
};
use dsh_client_ui_conversation::units::u117a::assembler::{
    ConversationAssembler, ConversationSnapshot, Event,
};
use dsh_client_ui_conversation::units::u117a::records::{ConversationNode, content_text};
use dsh_client_ui_conversation::units::u117c::{
    ContextBreakdown, ContextMeterDispatch, ContextMeterGesture, ContextMeterState,
    ContextPressureProjection, render_context_meter,
};
use dsh_client_ui_conversation::units::u121c::{
    CONTEXT_BREAKDOWN_KEY, CONTEXT_PRESSURE_KEY, decode_context_breakdown, decode_context_pressure,
};
use dsh_client_ui_directory_picker_native::units::u134c::LocalDirectoryPicker;
use dsh_client_ui_entry_customization::units::u139c::{
    self as entry_customization, Entry as SidebarMenuEntry, EntryFocusHandles, EntryIconRequest,
    EntryMenuFocusHandles, Region as EntryRegion,
};
use dsh_client_ui_open_in_app::units::u169a::{
    applications::app_label_key,
    locales::message as open_in_app_message,
    open_toast::OpenInAppToastSource,
    outcome::{OpenInAppOutcome, OpenInAppPathFailure},
    view::{
        Execute, OpenTargetApplication, OpenTargetButton, OpenTargetKind, OpenTargetOperation,
        OpenTargetSpec, Report, toast::OpenInAppToast,
    },
};
use dsh_client_ui_permission_presets::units::u147b::{
    self as permission_domain, Directory as PermissionDirectory, Mutation as PermissionMutation,
    Picker as PermissionPicker, Preset as PermissionPreset, Surface as PermissionSurface,
};
use dsh_client_ui_plugin_manager::units::u153b::presentation::translate as plugin_copy;
use dsh_client_ui_reference::units::u147c::{Kind as ReferenceKind, format_mention, next_mention};
use dsh_client_ui_schedule::units::u148a::copy::ScheduleCopy;
use dsh_client_ui_settings_account::units::u152b::{
    AccountUi, Balance as AccountBalanceUi, Command as AccountCommand,
    Identity as AccountIdentityUi, Phase as AccountPhaseUi, Profile as AccountProfileUi,
    Query as AccountQuery, SignOutImpact, Wallet as AccountWalletUi,
};
use dsh_client_ui_settings_account::units::u152c::links::{
    ContactConfig, ContactContext, authorize_url_with_theme, contact_url,
};
use dsh_client_ui_settings_account::units::u152c::locales::copy as account_copy;
use dsh_client_ui_settings_general::units::u158a::types::{
    BridgeReply, DesktopChannelBridge, DesktopChannelState, DesktopUpdateBridge,
    DesktopUpdatePresentation, Unsubscribe,
};
use dsh_client_ui_settings_general::units::u158a::{
    self as settings_shell, ConnectionIndicatorState, DesktopUpdateView, SettingsDocumentState,
    SettingsSectionRow, SettingsShellState, SettingsShortcutPresentation,
};
use dsh_client_ui_settings_general::units::u158b::commands::settings_open_shortcut;
use dsh_client_ui_settings_general::units::u158b::{
    SettingsSectionContribution, SettingsSectionFactory, SettingsSectionLabel,
    SettingsSectionRegistration, SettingsSectionRegistry,
};
use dsh_client_ui_settings_models::units::u155b::{
    CredentialOnboardingHost, DeepSeekOnboardingDialog, ModelsCopy, ModelsReply,
    OfficialCredentialTarget, OnboardingComplete, WelcomeNotice, WelcomeNoticeHost, WelcomeStatus,
};
use dsh_client_ui_settings_models::units::u155c::{
    self as models_join, ModelsSettingsStore, ModelsStatus,
};
use dsh_client_ui_settings_general::units::u158b::{
    self as desktop_shell, ChannelNoticeOutcome, DesktopChannelFileBridge, DesktopChannelSource,
    DesktopUpdateSource, client_build_version,
};
use dsh_client_ui_settings_general::units::u158b::views::render_host_release_prompt as render_host_release_change_prompt;
use dsh_client_ui_settings_general::units::u158b::{
    HostReleaseTracker, WebBootRelease, host_release_from_index_html,
};
use dsh_client_ui_settings_general::units::u158b::{
    composition as settings_composition,
    views::{SettingsPanelFocus, render_settings_panel},
};
use dsh_client_ui_settings_models::units::u155b::ModelsCopy;
use dsh_client_ui_settings_session_log::units::u152c::locales::copy as session_log_copy;
use dsh_client_ui_shortcuts::units::u142c::gpui_key_identity;
use dsh_client_ui_shortcuts::units::u142c::{
    self as shortcut_ui, ReferenceView, Write as ShortcutWrite, gpui_key_identity,
};
use dsh_client_ui_sidebar::units::u168a::{
    self as sidebar_shell, SidebarAction, SidebarPanelMetadata, SidebarState,
};
use dsh_client_ui_sidebar::units::u168b::official_entry;
use dsh_client_ui_sidebar_documentpreview::units::u164a::{
    face::document_content,
    model::ExcelLimits,
    registry::{
        DocumentLoadMode, DocumentPreviewDefinition, builtin_document_previews,
        matching_document_previews,
    },
    store::{DocumentFileBytes, RemoteFailure, TextPage, TextTabState},
    view::{
        DocumentData, DocumentPreview, DocumentPreviewEvent, DocumentPreviewSnapshot,
        derive_document_data,
    },
    zoom::ZoomPreference,
};
use dsh_client_ui_sidebar_files::units::u162a::{
    EntryKind as FileEntryKind, FilesController, FilesNavigatorView, WorkspaceEntry,
};
use dsh_client_ui_sidebar_right::units::u161a::{
    SidebarRightController, SidebarRightLayout, SidebarRightView, SidebarTabState, close_tab,
    occurrence_key, open_tab,
};
use dsh_client_ui_sidebar_terminal::units::u168c::{
    TerminalPhase, TerminalProcessState, TerminalStatus, fit_grid, status_locale_key,
    terminal_copy, terminal_cursor_colors, terminal_row_styled_text, terminal_status,
    terminal_visible_rows,
};
use dsh_client_ui_theme::units::u138a::{FontRole, ThemeRuntime, ThemeSettings, ThemeSnapshot};
use dsh_client_ui_theme::units::u138b::{
    AppearanceRow as ThemeAppearanceRow, FontSettingsGroup,
    shortcuts::{Gesture as FontSizeGesture, match_font_size_gesture},
};
use dsh_client_ui_workflow_run::units::u156c::{SessionId, SubagentAddress, WorkflowRunPanel};
use dsh_client_ui_workspace::units::u163a::locales::workspace_copy;
use dsh_client_ui_workspace::units::u163a::model as ui_workspace_model;
use dsh_client_ui_workspace::units::u163a::stores::WorkspaceViewStore;
use dsh_client_ui_workspace::units::u163a::tree::ArchivedFilter;
use dsh_client_ui_workspace::units::u163b::contract::{
    RowToast, SessionArchiveConfirmRequest, SessionRenameTarget, ToastActionId,
};
use dsh_client_ui_workspace::units::u163a::{
    WorkspaceBrowser, WorkspaceBrowserEvent, WorkspaceBrowserSnapshot, workspace_copy,
use dsh_client_ui_workspace::units::u163c::{
    ArchiveConfirmEvent, SessionArchiveConfirmView, SessionRenameEvent, SessionRenameView,
    WorkspaceToastEvent, WorkspaceToastView,
use dsh_client_ui_workspace::units::u163a::stores::{
    SessionGroupBy, SessionOrderBy, WorkspaceViewStore,
};
use dsh_client_ui_workspace::units::u163b::contract::SessionRenameTarget;
use dsh_client_ui_workspace::units::u163c::rename::{SessionRenameEvent, SessionRenameView};
use dsh_client_ui_workspace::units::u165c::ordering::{
    OrderingInputs, active_session_orders, ordered_flat_sessions, ordered_ungrouped_sessions,
    ordered_workspace_sessions, ungrouped_member_ids,
};
use dsh_client_ui_workspace::units::u165c::{
    BrowserSnapshot, WorkspaceBrowser, WorkspaceBrowserEvent,
};
use dsh_client_web::units::u143c::{
    BrowserActivationReport, SETTINGS_SECTIONS_SLOT, SettingsSectionContribution,
    activate_static_settings_manifest,
};
use dsh_host::supervisor::{BackendController, ProcessBackend};
use dsh_prelude::anyhow;
use dsh_ui_prelude::components::{icon_button, list_scroll_area, scroll_area, truncated};
use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::gpui::{
    self, App, Application, ClipboardItem, Context, Div, Entity, ExternalPaths, FocusHandle,
    Focusable, FontWeight, KeyBinding, KeyDownEvent, KeyUpEvent, ListAlignment, ListState,
    MouseButton, ScrollHandle, SharedString, Subscription, Timer, Window, actions, anchored,
    deferred, div, linear_color_stop, linear_gradient, point, prelude::*, px, relative,
    MouseButton, ScrollHandle, SharedString, Subscription, Timer, Window, actions, div,
    linear_color_stop, linear_gradient, prelude::*, px, relative,
    Focusable, FontWeight, KeyBinding, KeyDownEvent, ListAlignment, ListState, MouseButton,
    ScrollHandle, SharedString, Subscription, Task, Timer, Window, actions, div, linear_color_stop,
    linear_gradient, prelude::*, px, relative,
};
use dsh_ui_prelude::layout::{self, SidebarPresentation};
use dsh_ui_prelude::locale::ns;
use dsh_ui_prelude::metrics::{composer as cm, conversation as conv, radius, sidebar as sb};
use dsh_ui_prelude::theme::appearance_from_window;
use dsh_ui_prelude::window::{
    leading_chrome_clearance, main_window_options, windows_caption_controls,
};
use dsh_ui_prelude::{
    ActiveTheme, Appearance, Catalog, DshAssets, Elevation, FishLogo, FocusRing, InputModality,
    Locale, Localize, Platform, Theme, WindowDragRegion, icon,
};
use futures::future::{FutureExt, LocalBoxFuture};
use futures::{SinkExt, StreamExt};
use models_settings::NativeModelsSection;
use resilience::ResidencyLimits;
use serde_json::{Value, json};
use settings_integrations::{
    ClipboardWriteReceiver, ClipboardWriteSender, NativeAgentPresetsRemote, NativeClipboardWriter,
    NativeModelsHost, NativeRemoteConnectionRemote, NativeSettingsSchema,
    NativeSettingsUpdateRemote, remote_connection_call_raw, remote_connection_method_missing,
};
use settings_integrations::{NativeAgentPresetsRemote, NativeSettingsUpdateRemote};
use terminal::TerminalPresentation;
use workspace_files::{
    BINARY_PREVIEW_BYTES, FileOperationKind, WorkspaceBackend, available_open_apps,
    open_target_path,
};

actions!(
    dsh,
    [
        ToggleSidebar,
        ToggleFiles,
        NewSession,
        SendMessage,
        FocusNext,
        FocusPrevious,
        CloseDrawer,
        ToggleTerminal,
        NewTerminal,
        OpenSettings,
        Quit
    ]
);

/// Owns one installed main-session generation. Dropping the owner cancels the
/// foreground task before releasing the session reference, so a replaced poller
/// cannot outlive its reference or publish into a newer selection.
struct SessionRuntimeOwner {
    generation: u64,
    reference: Arc<SessionReference>,
    task: Option<gpui::Task<()>>,
}

impl SessionRuntimeOwner {
    fn new(generation: u64, reference: Arc<SessionReference>) -> Self {
        Self {
            generation,
            reference,
            task: None,
        }
    }
}

impl Drop for SessionRuntimeOwner {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            drop(task);
        }
        self.reference.release();
    }
}

/// Composer projections retained in typed scalar form. Copying only these
/// fixed-size wire views keeps projection residency independent of the rest of
/// the Session projection store (inbox, catalogs, and other variable-size keys).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ComposerProjectionValues {
    session_stats: Option<SessionStatsWireProjection>,
    token_usage: Option<TokenUsageWireProjection>,
    context_pressure: Option<ContextPressureProjection>,
    context_breakdown: Option<ContextBreakdown>,
}

fn composer_projection_values(session: &api::Session) -> ComposerProjectionValues {
    let projections = &session.projections;
    ComposerProjectionValues {
        session_stats: projections
            .get(SESSION_STATS_KEY)
            .and_then(|value| decode_session_stats(&value)),
        token_usage: projections
            .get(TOKEN_USAGE_KEY)
            .and_then(|value| decode_token_usage(&value)),
        context_pressure: projections
            .get(CONTEXT_PRESSURE_KEY)
            .and_then(|value| decode_context_pressure(&value)),
        context_breakdown: projections
            .get(CONTEXT_BREAKDOWN_KEY)
            .and_then(|value| decode_context_breakdown(&value)),
    }
#[derive(Clone, Debug, PartialEq, Eq)]
struct WorkspaceSessionHint {
    session_id: api::SessionId,
    workspace_id: String,
    path: String,
}

#[derive(Default)]
struct ChatRuntime {
    assembler: BrowserTranscriptAssembler,
    /// Latest central-event window awaiting one observer-time engine replacement.
    /// Superseded windows are dropped unread instead of retaining every raw event.
    pending_central_events: Option<Vec<CentralEvent>>,
    composer_projections: ComposerProjectionValues,
    /// Window-scoped composer statistics fallback, refolded with the window so
    /// it never outlives the entries it was derived from; 8 fixed counters.
    window_stats: WindowStats,
    /// Start time of the latest in-window `turn/start`; the running-turn clock
    /// shows bare status text while no start is loaded, exactly like the oracle.
    turn_start_ms: Option<i64>,
    entries: Vec<api::SessionEventLikeEntry>,
    session: Option<std::sync::Arc<api::Session>>,
    sessions: Option<std::sync::Arc<ClientSessions>>,
    session_client: Option<remote::HostUnaryClient>,
    workspaces: Option<Arc<ClientWorkspaceModel>>,
    workspace_follow: Option<remote::NativeWorkspaceFollowControl>,
    workspace_subscription: Option<workspace_api::WorkspaceSubscription>,
    active_session_id: Option<api::SessionId>,
    running_turn_start_ms: Option<i64>,
    session_runtime: Option<SessionRuntimeOwner>,
    session_generation: u64,
    active_workspace_hint: Option<WorkspaceSessionHint>,
    reference: Option<SessionReference>,
    terminals: Option<Arc<ClientTerminals>>,
    session_list_subscription: Option<Box<dyn Fn() + Send + Sync + 'static>>,
    error: Option<String>,
    revision: u64,
}

fn runtime_event(entry: &api::SessionEventLikeEntry) -> BrowserEvent {
    match entry {
        api::SessionEventLikeEntry::Event(event) => BrowserEvent {
            kind: event.event_type.clone(),
            seq: event.seq.max(0) as f64,
            time: event.time as f64,
            data: event.data.clone(),
            surface_op: event.surface_op.clone(),
            transient: false,
        },
        api::SessionEventLikeEntry::Transient(event) => BrowserEvent {
            kind: event.event_type.clone(),
            seq: event.seq.max(0.0),
            time: event.time as f64,
            data: serde_json::json!({
                "attemptId": event.data.attempt_id,
                "turn": event.data.turn,
                "step": event.data.step,
                "chunk": event.data.chunk,
            }),
            surface_op: None,
            transient: true,
        },
    }
}

fn runtime_chat_event(entry: &api::SessionEventLikeEntry) -> Option<ChatSessionEventLike> {
    let api::SessionEventLikeEntry::Event(event) = entry else {
        return None;
    };
    Some(ChatSessionEventLike {
        event_type: event.event_type.clone(),
        seq: event.seq.max(0) as u64,
        time: event.time.max(0) as u64,
        data: event.data.clone(),
        surface_op: event
            .surface_op
            .as_ref()
            .and_then(|op| serde_json::from_value::<ChatSurfaceOp>(op.clone()).ok()),
    })
}

fn runtime_central_event(entry: &api::SessionEventLikeEntry) -> CentralEvent {
    let event = runtime_event(entry);
    CentralEvent {
        type_name: event.kind,
        seq: event.seq.max(0.0) as u64,
        time: event.time as i64,
        data: event.data,
        transient: matches!(entry, api::SessionEventLikeEntry::Transient(_)),
        surface_op: match entry {
            api::SessionEventLikeEntry::Event(event) => event
                .surface_op
                .as_ref()
                .and_then(Value::as_str)
                .map(str::to_owned),
            api::SessionEventLikeEntry::Transient(_) => None,
        },
    }
}

fn running_turn_start_ms(entries: &[api::SessionEventLikeEntry]) -> Option<i64> {
    let mut open: Vec<(u64, i64)> = Vec::new();
    for entry in entries {
        let api::SessionEventLikeEntry::Event(event) = entry else {
            continue;
        };
        let Some(turn) = event.data.get("turn").and_then(Value::as_u64) else {
            continue;
        };
        match event.event_type.as_str() {
            "turn/start" => {
                if !open.iter().any(|(candidate, _)| *candidate == turn) {
                    open.push((turn, event.time));
                }
            }
            "turn/end" => open.retain(|(candidate, _)| *candidate != turn),
            _ => {}
        }
    }
    open.last().map(|(_, time)| *time)
}

impl ChatRuntime {
    fn owns_session_generation(&self, generation: u64) -> bool {
        self.session_runtime
            .as_ref()
            .is_some_and(|owner| owner.generation == generation)
    }

    fn snapshot(&self) -> BrowserTranscriptSnapshot {
        self.assembler.snapshot()
    fn rebuild(&mut self) {
        self.assembler
            .replace(self.entries.iter().map(runtime_event));
        // The composer statistics fallback folds the same settled conversation
        // nodes the oracle reads; the assembler is transient so the window is
        // never retained twice, and the fold itself is window-bounded.
        let conversation = ConversationAssembler::load(self.entries.iter().map(|entry| {
            let event = runtime_event(entry);
            Event {
                kind: event.kind,
                seq: event.seq.max(0.0) as u64,
                time: event.time as i64,
                data: event.data,
            }
        }));
        self.window_stats = derive_stats_from_conversation_nodes(conversation.nodes());
        self.turn_start_ms = self.entries.iter().rev().find_map(|entry| {
            if let api::SessionEventLikeEntry::Event(event) = entry
                && event.event_type == "turn/start"
            {
                Some(event.time)
            } else {
                None
            }
        });
    }

    /// Replace the contiguous window while retaining no duplicate raw event
    /// vector. Browser rows own transcript state; central workflow events are
    /// held only until the shell consumes them once.
    fn replace_window(
        &mut self,
        entries: Vec<api::SessionEventLikeEntry>,
        composer_projections: ComposerProjectionValues,
    ) {
        self.running_turn_start_ms = running_turn_start_ms(&entries);
        let central_events = entries.iter().map(runtime_central_event).collect();
        self.assembler.replace(entries.iter().map(runtime_event));
        self.pending_central_events = Some(central_events);
        self.composer_projections = composer_projections;
        self.revision = self.revision.saturating_add(1);
    }

    fn take_central_events(&mut self) -> Option<Vec<CentralEvent>> {
        self.pending_central_events.take()
    }

    fn send_text(&mut self, text: String) {
        let Some(session) = self.session.clone() else {
            self.error = Some("Host session is not connected".into());
            return;
        };
        session.begin_submission(BeginSubmissionInput {
            mode: PromptMode::Queue,
            text,
            attachments: Vec::new(),
            on_accept: None,
            on_retire: None,
        });
    }
}

fn install_session_runtime(
    runtime_entity: Entity<ChatRuntime>,
    sessions: std::sync::Arc<ClientSessions>,
    terminals: Arc<ClientTerminals>,
    session_id: api::SessionId,
    workspace_hint: Option<WorkspaceSessionHint>,
    cx: &mut App,
) {
    let Ok(reference) = sessions.retain(
        SessionTarget::Session(session_id.clone()),
        "mainView",
        vec!["conversation".into()],
        Some(true),
        None,
    ) else {
        let _ = runtime_entity.update(cx, |runtime, cx| {
            runtime.error = Some("Unable to retain session".into());
            cx.notify();
        });
        return;
    };
    let reference = Arc::new(reference);
    let entity = runtime_entity.clone();
    let generation = entity
        .update(cx, |runtime, cx| {
            let generation = runtime.session_generation.wrapping_add(1);
            runtime.session_generation = generation;
            if let Some(previous) = runtime.session_runtime.take() {
                drop(previous);
            }
            runtime.session_runtime =
                Some(SessionRuntimeOwner::new(generation, Arc::clone(&reference)));
            runtime.active_session_id = Some(session_id.clone());
            runtime.session = None;
            runtime.sessions = Some(sessions.clone());
            runtime.terminals = Some(terminals.clone());
            runtime.error = None;
            runtime.replace_window(Vec::new(), ComposerProjectionValues::default());
            cx.notify();
            generation
        })
        .unwrap_or(0);

    let weak = entity.downgrade();
    let ready_reference = Arc::clone(&reference);
    let task = cx.spawn(async move |cx| match ready_reference.ready().await {
    let _ = entity.update(cx, |runtime, cx| {
        let replace_hint = workspace_hint.is_some()
            || runtime
                .active_workspace_hint
                .as_ref()
                .map(|hint| &hint.session_id)
                != Some(&session_id);
        runtime.active_session_id = Some(session_id.clone());
        if replace_hint {
            runtime.active_workspace_hint = workspace_hint;
        }
        cx.notify();
    });
    cx.spawn(async move |cx| match reference.ready().await {
        Ok(binding) => {
            let source = binding.event_source.clone();
            let initial_window = source.snapshot();
            let initial_revision = initial_window.revision;
            let initial_entries = initial_window.entries;
            let initial_projections = composer_projection_values(&binding.session);
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let published = entity
                .update(cx, |runtime, cx| {
                    if !runtime.owns_session_generation(generation) {
                        return false;
                    }
                    runtime.session = Some(binding.session.clone());
                    runtime.sessions = Some(sessions.clone());
                    runtime.terminals = Some(terminals.clone());
                    runtime.replace_window(initial_entries, initial_projections);
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !published {
                return;
            }
            drop(entity);

            let session = binding.session.clone();
            let watched_session_id = session_id.clone();
            cx.spawn(async move |cx| {
                // Coalesce synchronous event/projection publication into one
                // bounded notification. The latest window is reread once per
                // generation instead of cloning it on a fixed polling timer.
                let (notice_tx, mut notice_rx) = tokio::sync::mpsc::channel::<()>(1);
                let event_notice = notice_tx.clone();
                let unsubscribe_events = source.subscribe(Arc::new(move || {
                    let _ = event_notice.try_send(());
                }));
                let projection_notice = notice_tx.clone();
                let unsubscribe_projections =
                    session.projections.subscribe_any(Arc::new(move || {
                        let _ = projection_notice.try_send(());
                    }));
                let _ = notice_tx.try_send(());
                drop(notice_tx);
                let mut revision = initial_revision;
                let mut last_projections = Some(initial_projections);
                loop {
                    tokio::select! {
                        notice = notice_rx.recv() => {
                            if notice.is_none() {
                                break;
                            }
                        }
                        _ = gpui::Timer::after(std::time::Duration::from_secs(1)) => {}
                    }
                    while notice_rx.try_recv().is_ok() {}
                    let Some(entity) = weak.upgrade() else {
                        break;
                    };
                    let session_still_active = entity
                        .update(cx, |runtime, _| runtime.owns_session_generation(generation))
                        .unwrap_or(false);
                    if !session_still_active {
                        break;
                    }
                    let window = source.snapshot();
                    let projections = composer_projection_values(&session);
                    let events_changed = window.revision != revision;
                    let projections_changed = last_projections != Some(projections);
                    if !events_changed && !projections_changed {
                        continue;
                    }
                    revision = window.revision;
                    last_projections = Some(projections);
                    let entries = window.entries;
                    let keep_watching = entity
                        .update(cx, |runtime, cx| {
                            if !runtime.owns_session_generation(generation) {
                                return false;
                            }
                            runtime.replace_window(entries, projections);
                            cx.notify();
                            true
                        })
                        .unwrap_or(false);
                    if !keep_watching {
                        break;
                    }
                }
                unsubscribe_events();
                unsubscribe_projections();
            })
            .detach();
        }
        Err(error) => {
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let _ = entity.update(cx, |runtime, cx| {
                if runtime.owns_session_generation(generation) {
                    runtime.error = Some(error);
                    cx.notify();
                }
            });
        }
    });
    let _ = entity.update(cx, |runtime, _cx| {
        if let Some(owner) = runtime.session_runtime.as_mut()
            && owner.generation == generation
        {
            owner.task = Some(task);
        }
    });
}

fn ui_session_list(
    list: &api::SessionListState,
    current_session: Option<&api::SessionId>,
) -> ui_workspace_model::SessionListState {
    let by_id = list
        .by_id
        .iter()
        .map(|(id, summary)| {
            let projection_values = summary
                .projection_values
                .as_ref()
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|(key, value)| {
                            value.as_str().map(|value| (key.clone(), value.to_owned()))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut retained_by = summary.retained_by.clone();
            if current_session == Some(id) {
                retained_by.insert("mainView".into(), 1);
            }
            (
                id.as_str().to_owned(),
                ui_workspace_model::SessionSummary {
                    id: id.as_str().to_owned(),
                    title: summary.title.clone(),
                    blank: summary.blank,
                    origin: summary
                        .origin
                        .map(|_| "subagent".to_owned())
                        .unwrap_or_default(),
                    running: summary.running,
                    updated_at: summary.updated_at.max(0) as u64,
                    cwd: summary.cwd.clone(),
                    retained_by,
                    projection_values,
                },
            )
        })
        .collect();
    let projections_by_session = list
        .projections_by_session
        .iter()
        .map(|(id, projection)| {
            let catalog = projection
                .values
                .get("subagentCatalog")
                .and_then(Value::as_array)
                .map(|entries| {
                    entries
                        .iter()
                        .filter_map(|entry| {
                            entry
                                .get("id")
                                .or_else(|| entry.get("sessionId"))
                                .and_then(Value::as_str)
                                .map(|id| ui_workspace_model::SubagentCatalogEntry {
                                    id: id.to_owned(),
                                })
                        })
                        .collect()
                })
                .unwrap_or_default();
            (
                id.as_str().to_owned(),
                ui_workspace_model::SessionProjectionValues {
                    subagent_catalog: catalog,
                },
            )
        })
        .collect();
    ui_workspace_model::SessionListState {
        ids: list.ids.iter().map(|id| id.as_str().to_owned()).collect(),
        by_id,
        projections_by_session,
        phase: match list.phase {
            api::SessionListPhase::Pending => ui_workspace_model::SnapshotPhase::Connecting,
            api::SessionListPhase::Ready => ui_workspace_model::SnapshotPhase::Ready,
        },
    }
}

fn ui_workspace_views(
    snapshot: &workspace_api::WorkspaceSnapshot,
) -> Vec<ui_workspace_model::WorkspaceView> {
    snapshot
        .items
        .iter()
        .map(|workspace| ui_workspace_model::WorkspaceView {
            workspace_id: workspace.workspace_id.clone(),
            path: workspace.path.clone(),
            title: workspace.title.clone(),
            created_at: workspace.created_at.clone(),
            session_ids: workspace.session_ids.clone(),
        })
        .collect()
}

struct WorkspaceBrowserProjection {
    groups: Vec<workspace_tree::GroupNode>,
    flat: Vec<SessionNode>,
    empty: bool,
}

fn project_workspace_browser(
fn project_browser_snapshot(
    session_list: &api::SessionListState,
    workspace_snapshot: Option<&workspace_api::WorkspaceSnapshot>,
    view_store: &WorkspaceViewStore,
) -> WorkspaceBrowserProjection {
    let list = ui_session_list(session_list);
    let mut workspaces = workspace_snapshot
        .map(ui_workspace_views)
        .unwrap_or_default();
    let archived = workspace_snapshot
        .map(|snapshot| snapshot.archived_session_ids.clone())
        .unwrap_or_default();
    let pinned = workspace_snapshot
        .map(|snapshot| snapshot.pinned_session_ids.clone())
        .unwrap_or_default();
    let row_state = workspace_tree::SessionRowState {
        pinned_session_ids: pinned,
        archived_session_ids: archived,
        archived_filter: view_store.state().archived_filter,
fn active_browser_session_orders(snapshot: &BrowserSnapshot) -> HashMap<String, Vec<String>> {
    let current_blank = snapshot
        .list
        .main_session_id()
        .and_then(|id| snapshot.list.by_id.get(id))
        .filter(|summary| summary.blank)
        .map(|summary| summary.id.clone());
    let row_state = dsh_client_ui_workspace::units::u163a::tree::SessionRowState {
        pinned_session_ids: snapshot.pinned_session_ids.clone(),
        archived_session_ids: snapshot.archived_session_ids.clone(),
        archived_filter: snapshot.archived_filter,
    };
    let inputs = OrderingInputs {
        list: &snapshot.list,
        order_by: snapshot.order_by,
        session_order_by_account: &snapshot.session_order_by_account,
        row_state,
        current_blank,
    };
    let workspaces: Vec<_> = snapshot
        .workspaces
        .iter()
        .map(|workspace| {
            let mut ordered = workspace.clone();
            ordered.session_ids = ordered_workspace_sessions(workspace, &inputs);
            ordered
        })
        .collect();
    let groups = workspace_tree::derive_groups(
        &list,
        &workspaces,
        &row_state,
        &statuses,
        &workspace_tree::TreeView {
            expanded_groups,
            ungrouped_order: Some(ungrouped_order),
        },
    );
    let flat = workspace_tree::derive_flat(&list, &flat_order, &row_state, &statuses);
    let empty = groups.is_empty() && flat.is_empty();
    WorkspaceBrowserProjection {
        groups,
        flat,
        empty,
    search_result_limit: usize,
    search_request: u64,
) -> BrowserSnapshot {
    let state = view_store.state();
    let (workspaces, archived_session_ids, pinned_session_ids, workspace_ready) =
        match workspace_snapshot {
            Some(snapshot) => (
                ui_workspace_views(snapshot),
                snapshot.archived_session_ids.clone(),
                snapshot.pinned_session_ids.clone(),
                matches!(snapshot.phase, workspace_api::WorkspaceListPhase::Ready),
            ),
            None => (Vec::new(), Vec::new(), Vec::new(), false),
        };
    BrowserSnapshot {
        wide: true,
        panel_active: false,
        list: ui_session_list(session_list),
        statuses: ui_workspace_model::SessionStatuses::new(),
        workspaces,
        workspace_ready,
        workspace_phase_ready: workspace_ready,
        archived_session_ids,
        pinned_session_ids,
        group_by: state.group_by,
        order_by: state.order_by,
        archived_filter: state.archived_filter,
        group_expansion: state.group_expansion.clone(),
        session_order_by_account: state.session_order_by_account.clone(),
        directory_flow_available: true,
        search_result_limit,
        search_request,
        home: std::env::var("HOME")
            .ok()
            .filter(|home| !home.is_empty())
            .or_else(|| {
                std::env::var("USERPROFILE")
                    .ok()
                    .filter(|home| !home.is_empty())
            }),
        search_shortcut_keys: None,
        add_shortcut_keys: None,
    }
    let ungrouped_members = ungrouped_member_ids(&snapshot.list, &snapshot.workspaces);
    let ungrouped = ordered_ungrouped_sessions(&ungrouped_members, &inputs);
    let flat = ordered_flat_sessions(&inputs);
    active_session_orders(&workspaces, &ungrouped, &flat)
}

fn recent_workspace_id(
    workspaces: &[workspace_api::WorkspaceView],
    sessions: &api::SessionListState,
) -> Option<String> {
    let mut selected = None;
    let mut selected_time = i64::MIN;
    for workspace in workspaces {
        let mut latest = i64::MIN;
        for session_id in &workspace.session_ids {
            if let Some(summary) = sessions
                .by_id
                .get(&api::SessionId::new(session_id.as_str()))
            {
                latest = latest.max(summary.updated_at);
            }
        }
        if latest == i64::MIN {
            latest = chrono::DateTime::parse_from_rfc3339(&workspace.created_at)
                .map(|time| time.timestamp_millis())
                .unwrap_or(0);
        }
        if selected.is_none() || latest > selected_time {
            selected = Some(workspace.workspace_id.clone());
            selected_time = latest;
        }
    }
    selected
}

async fn connect_workspace_session(
    sessions: Arc<ClientSessions>,
    workspaces: Arc<ClientWorkspaceModel>,
    workspace_id: String,
    agent_preset: Option<String>,
) -> Result<api::SessionId, String> {
) -> Result<WorkspaceSessionHint, String> {
    let workspace_snapshot = workspaces.snapshot();
    let workspace = workspace_snapshot
        .items
        .iter()
        .find(|workspace| workspace.workspace_id == workspace_id)
        .cloned()
        .ok_or_else(|| format!("unknown workspace {workspace_id}"))?;
    let session_list = sessions.list_snapshot();
    let blank = session_list.ids.iter().find(|id| {
        let Some(summary) = session_list.by_id.get(*id) else {
            return false;
        };
        let listed = summary
            .projection_values
            .as_ref()
            .and_then(|values| values.get("agentPreset"))
            .and_then(Value::as_str);
        let preset_compatible = agent_preset
            .as_deref()
            .is_none_or(|wanted| listed.is_none_or(|listed| listed == wanted));
        summary.blank
            && preset_compatible
            && summary.cwd.as_deref() == Some(workspace.path.as_str())
            && workspace
                .session_ids
                .iter()
                .any(|member| member == id.as_str())
            && !workspace_snapshot
                .archived_session_ids
                .iter()
                .any(|archived| archived == id.as_str())
            && agent_preset.as_ref().is_none_or(|preset| {
                summary
                    .projection_values
                    .as_ref()
                    .and_then(|values| values.get("agentPreset"))
                    .and_then(Value::as_str)
                    .is_none_or(|listed| listed == preset)
            })
    });
    let session_id = sessions
        .create(api::SessionCreateRequest {
            workspace_id: Some(api::WorkspaceId::new(workspace.workspace_id.clone())),
            cwd: None,
            session_id: blank.cloned(),
            agent_preset,
        })
        .await
        .map_err(|error| error.to_string())?;
    Ok(WorkspaceSessionHint {
        session_id,
        workspace_id: workspace.workspace_id,
        path: workspace.path,
    })
}

fn workspace_location_for_session(
    workspace_snapshot: &workspace_api::WorkspaceSnapshot,
    sessions: &api::SessionListState,
    session_id: &api::SessionId,
) -> Option<(String, String)> {
    if let Some(workspace) = workspace_snapshot.items.iter().find(|workspace| {
        workspace
            .session_ids
            .iter()
            .any(|id| id == session_id.as_str())
    }) {
        return Some((workspace.workspace_id.clone(), workspace.path.clone()));
    }
    let cwd = select_session_directory(sessions, session_id)?;
    workspace_snapshot
        .items
        .iter()
        .find(|workspace| workspace.path == cwd)
        .map(|workspace| (workspace.workspace_id.clone(), workspace.path.clone()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FileWorkspaceTarget {
    Manual,
    Rooted { key: String, path: String },
    Unresolved,
}

/// Resolve the file root owned by the active Session. The projected Session
/// working directory (then catalog cwd) is the access boundary, exactly as the
/// Host workspace-files scope resolves it. A matching Workspace path supplies
/// the stable workspace key; registered membership and creation hints bridge
/// catalog rows whose cwd projection has not arrived yet. A missing catalog
/// row is unresolved rather than a wrong root; only sessionless or explicitly
/// cwd-less state uses the launch root.
fn file_workspace_target_for_session(
    workspace_snapshot: Option<&workspace_api::WorkspaceSnapshot>,
    sessions: &api::SessionListState,
    active_session_id: Option<&api::SessionId>,
) -> FileWorkspaceTarget {
    let Some(session_id) = active_session_id else {
        return FileWorkspaceTarget::Manual;
    };
    if let Some(cwd) = select_session_directory(sessions, session_id) {
        if let Some(workspace) = workspace_snapshot.and_then(|snapshot| {
            snapshot
                .items
                .iter()
                .find(|workspace| workspace.path == cwd)
        }) {
            return FileWorkspaceTarget::Rooted {
                key: format!("workspace:{}", workspace.workspace_id),
                path: workspace.path.clone(),
            };
        }
        return FileWorkspaceTarget::Rooted {
            key: format!("cwd:{cwd}"),
            path: cwd,
        };
    }
    if let Some(workspace) = workspace_snapshot.and_then(|snapshot| {
        snapshot.items.iter().find(|workspace| {
            workspace
                .session_ids
                .iter()
                .any(|id| id == session_id.as_str())
        })
    }) {
        return FileWorkspaceTarget::Rooted {
            key: format!("workspace:{}", workspace.workspace_id),
            path: workspace.path.clone(),
        };
    }
    if sessions.by_id.contains_key(session_id) {
        FileWorkspaceTarget::Manual
    } else {
        FileWorkspaceTarget::Unresolved
    }
}

fn file_workspace_target_with_hint(
    workspace_hint: Option<&WorkspaceSessionHint>,
    workspace_snapshot: Option<&workspace_api::WorkspaceSnapshot>,
    sessions: &api::SessionListState,
    active_session_id: Option<&api::SessionId>,
) -> FileWorkspaceTarget {
    let target = file_workspace_target_for_session(workspace_snapshot, sessions, active_session_id);
    if matches!(target, FileWorkspaceTarget::Rooted { .. }) {
        return target;
    }
    if let Some(hint) = workspace_hint {
        if Some(&hint.session_id) == active_session_id {
            return FileWorkspaceTarget::Rooted {
                key: format!("workspace:{}", hint.workspace_id),
                path: hint.path.clone(),
            };
        }
    }
    target
}

fn row_resident_bytes(row: &Row) -> usize {
    let text_bytes =
        match row {
            Row::User {
                text, attachments, ..
            } => text.len() + attachments.iter().map(String::len).sum::<usize>(),
            Row::Assistant { text, metadata, .. } => {
                text.len() + metadata.as_ref().map_or(0, String::len)
            }
            Row::Reasoning { text, .. } | Row::Notice { text, .. } | Row::Error { text, .. } => {
                text.len()
            }
            Row::Process { title, running, .. } => {
                title.len() + running.as_ref().map_or(0, String::len)
            }
            Row::Tool {
                args_raw,
                result_text,
                metadata,
                ..
            } => args_raw.len() + result_text.len() + metadata.as_ref().map_or(0, String::len),
            Row::Command {
                title,
                summary,
                body,
                ..
            } => title.len() + summary.len() + body.as_ref().map_or(0, String::len),
            Row::Compaction {
                progress,
                fallback_summary,
                ..
            } => fallback_summary.as_ref().map_or(0, String::len) + match progress {
                Some(
                    dsh_client_ui_conversation::units::u117a::records::CompactionProgress::Ended {
                        error: Some(error),
                    },
                ) => error.len(),
                _ => 0,
            },
            _ => 0,
        };
    std::mem::size_of::<Row>() + text_bytes
}

#[derive(Clone)]
pub(crate) struct HostBridge {
    pub(crate) backend: Option<Arc<BackendController<ProcessBackend>>>,
    pub(crate) runtime: tokio::runtime::Handle,
}

#[derive(Clone, Debug)]
pub(crate) struct HostRpcError {
    pub code: String,
    pub message: String,
    pub details: Value,
}

impl HostRpcError {
    fn transport(message: impl Into<String>) -> Self {
        Self {
            code: "transport/unavailable".into(),
            message: message.into(),
            details: json!({}),
        }
    }
}

#[derive(Debug)]
struct HostEvent {
    method: &'static str,
    result: Result<Value, String>,
}

/// Authorized account-notification Remote facade. It reuses the authenticated
/// Host bridge and keeps server-authored rosters inside the same small account
/// detail budget before they enter the lifecycle or render store.
struct NativeNotificationRemote {
    bridge: HostBridge,
    locale: Arc<std::sync::Mutex<String>>,
}

fn notification_client_metadata(locale: &str) -> Value {
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "locale": locale,
        "timezoneOffsetSeconds": chrono::Local::now().offset().local_minus_utc(),
    })
}

#[async_trait::async_trait]
impl NotificationRemote for NativeNotificationRemote {
    async fn read(&self, locale: &str) -> anyhow::Result<Option<AccountNotificationBatch>> {
        if let Ok(mut active) = self.locale.lock() {
            *active = locale.to_owned();
        }
        let Some(backend) = self.bridge.backend.clone() else {
            anyhow::bail!("desktop backend is unavailable");
        };
        let value = host_rpc_named(
            &backend,
            "account/getNotifications",
            json!({ "client": notification_client_metadata(locale) }),
        )
        .await
        .map_err(|error| anyhow::anyhow!(error))?;
        if value.is_null() {
            return Ok(None);
        }
        if !HarnessShell::account_detail_allowed(&value) {
            anyhow::bail!("notification batch exceeded budget");
        }
        Ok(Some(serde_json::from_value(value)?))
    }

    async fn read_content(
        &self,
        id: &AccountNotificationId,
        locale: &str,
    ) -> anyhow::Result<Option<account_notifications::AccountNotification>> {
        let Some(backend) = self.bridge.backend.clone() else {
            anyhow::bail!("desktop backend is unavailable");
        };
        let value = host_rpc_named(
            &backend,
            "account/getNotificationContent",
            json!({
                "id": id.as_str(),
                "client": notification_client_metadata(locale),
            }),
        )
        .await
        .map_err(|error| anyhow::anyhow!(error))?;
        if value.is_null() {
            return Ok(None);
        }
        if !HarnessShell::account_detail_allowed(&value) {
            anyhow::bail!("notification content exceeded budget");
        }
        Ok(Some(serde_json::from_value(value)?))
    }

    async fn report_event(
        &self,
        id: &AccountNotificationId,
        event: AccountNotificationEvent,
    ) -> anyhow::Result<bool> {
        let Some(backend) = self.bridge.backend.clone() else {
            anyhow::bail!("desktop backend is unavailable");
        };
        host_rpc_named(
            &backend,
            "account/reportNotificationEvent",
            json!({
                "id": id.as_str(),
                "event": event,
                "client": notification_client_metadata(
                    &self.locale.lock().map(|locale| locale.clone()).unwrap_or_default(),
                ),
            }),
        )
        .await
        .map_err(|error| anyhow::anyhow!(error))?
        .as_bool()
        .ok_or_else(|| anyhow::anyhow!("invalid notification report response"))
    }
const COMPACTION_OPEN_EVENT: &str = "compaction/open";
const COMPACTION_SETTLED_EVENT: &str = "compaction/settled";
const MAX_COMPACTION_PREVIEW_BYTES: usize = 256 * 1024;
const MAX_COMPACTION_PREVIEW_TABS: usize = 16;

fn clip_text_bytes(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let mut end = max_bytes.saturating_sub(1);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push('…');
}

/// Session-history backend used by the canonical compaction preview opener.
/// It retains no event payload beyond the current RPC future; the opened
/// Markdown is owned by the sidebar tab and dropped when that tab closes.
struct NativeCompactionBackend {
    client: remote::HostUnaryClient,
    sessions: Arc<ClientSessions>,
    events: mpsc::Sender<HostEvent>,
}

#[async_trait]
impl CompactionPreviewBackend for NativeCompactionBackend {
    fn subagent_address(&self, session_id: &str) -> Option<SubagentSessionAddress> {
        let address = self
            .sessions
            .subagent_address(&api::SessionId::from(session_id))?;
        let mode = serde_json::to_value(address.mode)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_else(|| "unknown".into());
        Some(SubagentSessionAddress {
            parent_session_id: address.parent_session_id.to_string(),
            child_session_id: address.child_session_id.to_string(),
            mode,
        })
    }

    async fn events_through(
        &self,
        address: &CompactionSessionAddress,
        summary_seq: u64,
    ) -> Result<Vec<CompactionEventRecord>, CompactionEventsFailure> {
        let address = match address {
            CompactionSessionAddress::Session { session_id } => api::SessionAddress::Session {
                session_id: api::SessionId::from(session_id.as_str()),
            },
            CompactionSessionAddress::Subagent(child) => api::SessionAddress::Subagent {
                parent_session_id: api::SessionId::from(child.parent_session_id.as_str()),
                child_session_id: api::SessionId::from(child.child_session_id.as_str()),
                mode: match child.mode.as_str() {
                    "one-shot" => api::SubagentMode::OneShot,
                    "continuable" => api::SubagentMode::Continuable,
                    "external" => api::SubagentMode::External,
                    _ => api::SubagentMode::Unknown,
                },
            },
        };
        let request = api::SessionPageRequest {
            address,
            through_seq: Some(summary_seq as i64),
            before_seq: None,
            max_messages: Some(1),
            turn_window: None,
        };
        let page = self
            .client
            .session_events_page(&request)
            .await
            .map_err(|error| CompactionEventsFailure(error.message))?;
        Ok(page
            .records
            .into_iter()
            .map(|record| CompactionEventRecord {
                seq: record.event.seq.max(0) as u64,
                event_type: record.event.event_type,
                data: record.event.data,
            })
            .collect())
    }

    fn open_summary_markdown(&self, key: String, mut markdown: String) {
        clip_text_bytes(&mut markdown, MAX_COMPACTION_PREVIEW_BYTES);
        let _ = self.events.send(HostEvent {
            method: COMPACTION_OPEN_EVENT,
            result: Ok(json!({"key": key, "markdown": markdown})),
        });
    }
}

fn sidebar_right_body(
    pane: &dsh_client_ui_sidebar_right::units::u161a::SidebarPaneState,
    _cx: &mut Context<SidebarRightView>,
) -> SharedString {
    let Some(active) = pane.active.as_deref() else {
        return SharedString::from("");
    };
    pane.tabs
        .iter()
        .find(|tab| {
            tab.id == "compaction-summary"
                && dsh_client_ui_sidebar_right::units::u161a::occurrence_key(tab) == active
        })
        .and_then(|tab| tab.resource.clone())
        .unwrap_or_default()
        .into()
}

impl HostBridge {
    fn spawn_rpc(&self, method: &'static str, args: Vec<Value>, events: mpsc::Sender<HostEvent>) {
        let Some(backend) = self.backend.clone() else {
            let _ = events.send(HostEvent {
                method,
                result: Err("desktop backend is unavailable".into()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = host_rpc(&backend, method, args).await;
            let _ = events.send(HostEvent { method, result });
        });
    }

    fn spawn_rpc_named(&self, method: &'static str, args: Value, events: mpsc::Sender<HostEvent>) {
        let Some(backend) = self.backend.clone() else {
            let _ = events.send(HostEvent {
                method,
                result: Err("desktop backend is unavailable".into()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = host_rpc_named(&backend, method, args).await;
            let _ = events.send(HostEvent { method, result });
    /// Object-shaped generated-Remote call used by namespaces whose public
    /// parameters are named, as Typert serializes them in the oracle client.
    pub(crate) fn rpc_local_object(
        &self,
        method: &'static str,
        args: Value,
    ) -> LocalBoxFuture<'static, Result<Value, HostRpcError>> {
        let Some(backend) = self.backend.clone() else {
            return async move { Err(HostRpcError::transport("desktop backend is unavailable")) }
                .boxed_local();
        };
        let task = self
            .runtime
            .spawn(async move { host_rpc_typed_value(&backend, method, args).await });
        async move {
            task.await
                .map_err(|error| HostRpcError::transport(format!("Host task failed: {error}")))?
        }
        .boxed_local()
    }

    /// Subscribe to the Host `$events` stream and republish each emit frame on
    /// the shell's local event channel. The stream reconnects with bounded
    /// backoff so restart/sync notices survive Host reloads.
    pub(crate) fn spawn_events_stream(&self, events: mpsc::Sender<HostEvent>) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.runtime.spawn(async move {
            let mut failures = 0_u32;
            loop {
                let connected: Result<(), String> = async {
                    let Some((_, process_backend)) = backend.host() else {
                        return Err("desktop backend is not ready".to_owned());
                    };
                    let process = process_backend
                        .process()
                        .ok_or_else(|| "desktop host process is not ready".to_owned())?;
                    let mut ready_receiver = process.ready_receiver();
                    let ready = ready_receiver
                        .wait_for(Option::is_some)
                        .await
                        .map_err(|_| "desktop host readiness channel closed".to_owned())?
                        .clone()
                        .expect("ready receiver settled")
                        .map_err(|error| error.to_string())?;
                    let mut url = format!("{}/api/remote.mux", ready.url.trim_end_matches('/'));
                    if let Some(rest) = url.strip_prefix("https://") {
                        url = format!("wss://{rest}");
                    } else if let Some(rest) = url.strip_prefix("http://") {
                        url = format!("ws://{rest}");
                    }
                    let request = tokio_tungstenite::tungstenite::http::Request::builder()
                        .uri(url)
                        .header("cookie", ready.authentication_cookie)
                        .header("origin", ready.url)
                        .body(())
                        .map_err(|error| error.to_string())?;
                    let (socket, _) = tokio_tungstenite::connect_async(request)
                        .await
                        .map_err(|error| error.to_string())?;
                    let (mut writer, mut reader) = socket.split();
                    let open = json!({
                        "type": "open",
                        "streamId": uuid::Uuid::new_v4().to_string(),
                        "endpoint": "$events",
                        "payload": { "args": {} },
                    });
                    writer
                        .send(tokio_tungstenite::tungstenite::Message::Text(
                            open.to_string().into(),
                        ))
                        .await
                        .map_err(|error| error.to_string())?;
                    // A replacement generation cannot replay notifications missed while
                    // the socket was down. Ask lifecycle subscribers to reconcile their
                    // baseline once the new logical stream is open.
                    let _ = events.send(HostEvent {
                        method: "$events",
                        result: Ok(json!({
                            "event": "plugin-manager/changed",
                            "args": [{ "reason": "connection-replaced" }],
                        })),
                    });
                    while let Some(message) = reader.next().await {
                        let Ok(tokio_tungstenite::tungstenite::Message::Text(text)) = message
                        else {
                            continue;
                        };
                        let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                            continue;
                        };
                        if frame.get("type").and_then(Value::as_str) != Some("item") {
                            continue;
                        }
                        let value = frame.get("value").cloned().unwrap_or(Value::Null);
                        if value.get("type").and_then(Value::as_str) != Some("emit") {
                            continue;
                        }
                        if events
                            .send(HostEvent {
                                method: "$events",
                                result: Ok(json!({
                                    "event": value.get("event").cloned().unwrap_or(Value::Null),
                                    "args": value.get("args").cloned().unwrap_or(Value::Null),
                                })),
                            })
                            .is_err()
                        {
                            return Err("shell event receiver closed".to_owned());
                        }
                    }
                    Err("Host events stream closed".to_owned())
                }
                .await;
                if connected
                    .as_ref()
                    .err()
                    .is_some_and(|error| error == "shell event receiver closed")
                {
                    break;
                }
                failures = failures.saturating_add(1).min(6);
                tokio::time::sleep(Duration::from_millis(250 * u64::from(failures))).await;
            }
    /// Probe the served Host index for its published boot release and report
    /// it as a `shell/hostBootProbe` event: the decoded release JSON, null
    /// when the Host publishes none, or an Err when the probe never read the
    /// index (which is no evidence about the Host release at all).
    fn spawn_boot_probe(&self, events: mpsc::Sender<HostEvent>) {
        const METHOD: &'static str = "shell/hostBootProbe";
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.runtime.spawn(async move {
            let result = host_boot_release(&backend)
                .await
                .map(|release| match release {
                    Some(release) => json!({
                        "version": release.version,
                        "commit": release.commit,
                    }),
                    None => Value::Null,
                });
            let _ = events.send(HostEvent {
                method: METHOD,
                result,
            });
        });
    }

    /// Positional generated-Remote call bridged from the Host Tokio runtime
    /// into a local future. GPUI feature controllers may await it without a
    /// Tokio reactor in their own executor context.
    pub(crate) fn rpc_local(
        &self,
        method: &'static str,
        args: Vec<Value>,
    ) -> LocalBoxFuture<'static, Result<Value, HostRpcError>> {
        let Some(backend) = self.backend.clone() else {
            return async move { Err(HostRpcError::transport("desktop backend is unavailable")) }
                .boxed_local();
        };
        let task = self
            .runtime
            .spawn(async move { host_rpc_typed(&backend, method, args).await });
        async move {
            task.await
                .map_err(|error| HostRpcError::transport(format!("Host task failed: {error}")))?
        }
        .boxed_local()
    }

    /// Generated-Remote call whose arguments already have their exact wire
    /// field names. Typert payloads are objects, not positional arrays.
    pub(crate) fn rpc_local_object(
        &self,
        method: &'static str,
        args: Value,
    ) -> LocalBoxFuture<'static, Result<Value, HostRpcError>> {
        let Some(backend) = self.backend.clone() else {
            return async move { Err(HostRpcError::transport("desktop backend is unavailable")) }
                .boxed_local();
        };
        let task = self
            .runtime
            .spawn(async move { host_rpc_typed_object(&backend, method, args).await });
        async move {
            task.await
                .map_err(|error| HostRpcError::transport(format!("Host task failed: {error}")))?
        }
        .boxed_local()
    }
}

fn permission_catalog_text(
    preset: &Value,
    key: &str,
    budget: usize,
    total_text: &mut usize,
) -> Result<String, String> {
    const TOTAL_TEXT_BUDGET: usize = 64 * 1024;

    let text = preset
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("permission preset missing {key}"))?;
    if text.len() > budget {
        return Err("permission catalog exceeded the shell text memory budget".into());
    }
    *total_text = total_text.saturating_add(text.len());
    if *total_text > TOTAL_TEXT_BUDGET {
        return Err("permission catalog exceeded the shell catalog memory budget".into());
    }
    Ok(text.to_owned())
}

fn parse_permission_catalog(value: Value) -> Result<permission_domain::Catalog, String> {
    const OPTION_BUDGET: usize = 64;
    const TEXT_BUDGET: usize = 4 * 1024;
    const DESCRIPTION_BUDGET: usize = 8 * 1024;
    const TOTAL_TEXT_BUDGET: usize = 64 * 1024;

    let mut total_text = 0usize;
    let mut presets = |key: &str| -> Result<Vec<PermissionPreset>, String> {
        let rows = value
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("permission catalog missing {key}"))?;
        if rows.len() > OPTION_BUDGET {
            return Err(format!(
                "permission catalog exceeded the {OPTION_BUDGET}-option shell memory budget"
            ));
        }
        rows.iter()
            .map(|preset| {
                let description = preset.get("description").and_then(Value::as_str);
                if let Some(description) = description {
                    if description.len() > DESCRIPTION_BUDGET {
                        return Err(
                            "permission catalog exceeded the shell description memory budget"
                                .into(),
                        );
                    }
                    total_text = total_text.saturating_add(description.len());
                    if total_text > TOTAL_TEXT_BUDGET {
                        return Err(
                            "permission catalog exceeded the shell catalog memory budget".into(),
                        );
                    }
                }
                Ok(PermissionPreset {
                    value: permission_catalog_text(preset, "value", TEXT_BUDGET, &mut total_text)?,
                    name: permission_catalog_text(preset, "name", TEXT_BUDGET, &mut total_text)?,
                    description: description.map(str::to_owned),
                })
            })
            .collect()
    };
    let catalog = permission_domain::Catalog {
        session_options: presets("options")?,
        default_options: presets("defaultOptions")?,
        default_preset: {
            let default = value
                .get("defaultPreset")
                .and_then(Value::as_str)
                .ok_or_else(|| "permission catalog missing defaultPreset".to_owned())?;
            if default.len() > TEXT_BUDGET {
                return Err("permission catalog exceeded the shell text memory budget".into());
            }
            default.to_owned()
        },
    };
    Ok(catalog)
}

fn permission_mutation_args(mutation: &PermissionMutation) -> Vec<Value> {
    let ops = json!([{ "op": "set", "path": ["defaultPreset"], "value": mutation.preset.clone() }]);
    let mut args = vec![json!("permission"), ops];
    if let Some(revision) = mutation.settings_revision {
        args.push(json!(revision));
    }
    args
}

async fn permission_event_generation(
    bridge: &HostBridge,
    events: &mpsc::Sender<HostEvent>,
    invalidation_pending: &Arc<AtomicBool>,
    settings_invalidation_pending: &Arc<AtomicBool>,
) -> Result<(), HostRpcError> {
    use tokio_tungstenite::tungstenite::Message;

    let backend = bridge
        .backend
        .clone()
        .ok_or_else(|| HostRpcError::transport("desktop backend is unavailable"))?;
    let (base_url, cookie) = host_ready_metadata(&backend).await?;
    let mut url = format!("{}/api/remote.mux", base_url.trim_end_matches('/'));
    if let Some(rest) = url.strip_prefix("https://") {
        url = format!("wss://{rest}");
    } else if let Some(rest) = url.strip_prefix("http://") {
        url = format!("ws://{rest}");
    }
    let request = tokio_tungstenite::tungstenite::http::Request::builder()
        .uri(url)
        .header("cookie", cookie)
        .header("origin", base_url)
        .body(())
        .map_err(|error| {
            HostRpcError::transport(format!("Remote event request failed: {error}"))
        })?;
    let socket_config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
        .read_buffer_size(16 * 1024)
        .write_buffer_size(8 * 1024)
        .max_write_buffer_size(64 * 1024)
        .max_message_size(Some(64 * 1024))
        .max_frame_size(Some(16 * 1024));
    let (socket, _) =
        tokio_tungstenite::connect_async_with_config(request, Some(socket_config), false)
            .await
            .map_err(|error| {
                HostRpcError::transport(format!("Remote event socket failed: {error}"))
            })?;
    let (mut writer, mut reader) = socket.split();
    let stream_id = uuid::Uuid::new_v4().to_string();
    let open = json!({
        "type": "open",
        "streamId": stream_id.clone(),
        "endpoint": "$events",
        "payload": { "args": {} },
    });
    writer
        .send(Message::Text(open.to_string().into()))
        .await
        .map_err(|error| HostRpcError::transport(format!("Remote event open failed: {error}")))?;
    let mut ready = false;
    while let Some(message) = reader.next().await {
        let message = message.map_err(|error| {
            HostRpcError::transport(format!("Remote event read failed: {error}"))
        })?;
        let Message::Text(text) = message else {
            if matches!(message, Message::Close(_)) {
                break;
            }
            continue;
        };
        let frame: Value = serde_json::from_str(&text).map_err(|error| {
            HostRpcError::transport(format!("Remote event frame was invalid JSON: {error}"))
        })?;
        if frame.get("streamId").and_then(Value::as_str) != Some(stream_id.as_str()) {
            continue;
        }
        match frame.get("type").and_then(Value::as_str) {
            Some("item") => {
                let value = frame.get("value").cloned().unwrap_or(Value::Null);
                if !ready {
                    if value.get("type").and_then(Value::as_str) != Some("ready") {
                        return Err(HostRpcError::transport(
                            "Remote event stream did not begin with ready",
                        ));
                    }
                    ready = true;
                    let _ = events.send(HostEvent {
                        method: "permissionPresets/events-ready",
                        result: Ok(Value::Null),
                    });
                    continue;
                }
                if value.get("type").and_then(Value::as_str) == Some("emit") {
                    let (method, pending) = match value.get("event").and_then(Value::as_str) {
                        Some("permission-presets/catalog-changed") => {
                            ("permission-presets/catalog-changed", invalidation_pending)
                        }
                        Some("settings/document-updated") => {
                            ("settings/document-updated", settings_invalidation_pending)
                        }
                        _ => continue,
                    };
                    if !pending.swap(true, Ordering::SeqCst)
                        && events
                            .send(HostEvent {
                                method,
                                result: Ok(Value::Null),
                            })
                            .is_err()
                    {
                        pending.store(false, Ordering::SeqCst);
                        return Err(HostRpcError::transport(
                            "Remote event listener receiver is closed",
                        ));
                    }
                }
            }
            Some("error") => {
                let message = frame
                    .get("error")
                    .and_then(|error| error.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("Remote event stream failed");
                return Err(HostRpcError::transport(message.to_owned()));
            }
            Some("end") => {
                return Err(HostRpcError::transport(
                    "Remote event stream ended unexpectedly",
                ));
            }
            _ => {}
        }
    }
    Err(HostRpcError::transport(
        "Remote event stream carrier disconnected",
    ))
}

fn start_permission_event_listener(
    bridge: HostBridge,
    events: mpsc::Sender<HostEvent>,
    invalidation_pending: Arc<AtomicBool>,
    settings_invalidation_pending: Arc<AtomicBool>,
) {
    let runtime = bridge.runtime.clone();
    runtime.spawn(async move {
        loop {
            let _ = permission_event_generation(
                &bridge,
                &events,
                &invalidation_pending,
                &settings_invalidation_pending,
            )
            .await;
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    });
}

async fn host_origin(
    backend: &Arc<BackendController<ProcessBackend>>,
) -> Result<String, HostRpcError> {
    let (_, process_backend) = backend
        .host()
        .ok_or_else(|| HostRpcError::transport("desktop backend is not ready"))?;
    let process = process_backend
        .process()
        .ok_or_else(|| HostRpcError::transport("desktop host process is not ready"))?;
    let mut ready_receiver = process.ready_receiver();
    let ready = ready_receiver
        .wait_for(Option::is_some)
        .await
        .map_err(|_| HostRpcError::transport("desktop host readiness channel closed"))?
        .clone()
        .expect("ready receiver settled")
        .map_err(|error| HostRpcError::transport(error.to_string()))?;
    let url = reqwest::Url::parse(&ready.url)
        .map_err(|error| HostRpcError::transport(format!("invalid Host URL: {error}")))?;
    Ok(url.origin().ascii_serialization())
}

/// Byte ceiling for one probed index page; the boot row sits in the head of
/// a small document, so anything past the budget is truncated before parsing
/// rather than retained whole.
const BOOT_PROBE_BUDGET: usize = 1024 * 1024;

/// Fetch the Host index page and decode the boot release its injections
/// publish. Errors mean the index could not be read at all; `Ok(None)` means
/// the read Host publishes no release identity.
async fn host_boot_release(
    backend: &Arc<BackendController<ProcessBackend>>,
) -> Result<Option<WebBootRelease>, String> {
    let (_, process_backend) = backend
        .host()
        .ok_or_else(|| "desktop backend is not ready".to_owned())?;
    let process = process_backend
        .process()
        .ok_or_else(|| "desktop host process is not ready".to_owned())?;
    let mut ready_receiver = process.ready_receiver();
    let ready = ready_receiver
        .wait_for(Option::is_some)
        .await
        .map_err(|_| "desktop host readiness channel closed".to_owned())?
        .clone()
        .expect("ready receiver settled")
        .map_err(|error| error.to_string())?;
    let url = format!("{}/", ready.url.trim_end_matches('/'));
    let response = reqwest::Client::new()
        .get(url)
        .header(reqwest::header::COOKIE, ready.authentication_cookie)
        .send()
        .await
        .map_err(|error| format!("host boot probe transport failure: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "host boot probe transport failure: HTTP {}",
            response.status()
        ));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|error| format!("host boot probe read failure: {error}"))?;
    let bounded = &bytes[..bytes.len().min(BOOT_PROBE_BUDGET)];
    let html = String::from_utf8_lossy(bounded);
    Ok(host_release_from_index_html(&html))
}

async fn host_rpc(
    backend: &Arc<BackendController<ProcessBackend>>,
    method: &str,
    args: Vec<Value>,
) -> Result<Value, String> {
    host_rpc_typed(backend, method, args)
        .await
        .map_err(|error| error.message)
}

/// Invoke a generated Remote endpoint with its required plain-object argument map.
/// Account methods follow the public gateway contract rather than the legacy
/// positional compatibility shape still used by older shell settings calls.
async fn host_rpc_named(
async fn host_ready_metadata(
    backend: &Arc<BackendController<ProcessBackend>>,
    method: &str,
    args: Value,
) -> Result<Value, String> {
    let (base_url, cookie) = remote::host_ready_endpoint(backend).await?;
    let url = format!("{}/api/{method}", base_url.trim_end_matches('/'));
    let body = json!({
        "type": "client-request",
        "rpcId": uuid::Uuid::new_v4().to_string(),
        "method": method,
        "payload": { "args": args },
    });
    let response = reqwest::Client::new()
        .post(url)
        .header(reqwest::header::COOKIE, cookie)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|error| format!("transport failure for {method}: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "transport failure for {method}: HTTP {}",
            response.status()
        ));
    }
    let envelope: Value = response
        .json()
        .await
        .map_err(|error| format!("invalid response for {method}: {error}"))?;
    let result = envelope
        .get("result")
        .ok_or_else(|| format!("invalid response for {method}: missing result"))?;
    if result.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(result.get("value").cloned().unwrap_or(Value::Null))
    } else {
        let error = result.get("error").cloned().unwrap_or_else(|| json!({}));
        Err(error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("remote call failed")
            .to_owned())
    }
}

pub(crate) async fn host_rpc_typed(
    backend: &Arc<BackendController<ProcessBackend>>,
    method: &str,
    args: Vec<Value>,
) -> Result<Value, HostRpcError> {
    host_rpc_payload(backend, method, json!(args)).await
}

pub(crate) async fn host_rpc_typed_object(
    backend: &Arc<BackendController<ProcessBackend>>,
    method: &str,
    args: Value,
) -> Result<Value, HostRpcError> {
    host_rpc_payload(backend, method, args).await
}

async fn host_rpc_payload(
    host_rpc_typed_value(backend, method, Value::Array(args)).await
}

pub(crate) async fn host_rpc_typed_value(
    args: Vec<Value>,
) -> Result<Value, HostRpcError> {
    host_rpc_args_typed(backend, method, json!(args)).await
}

/// Generated Typert unary call with its exact named-argument object.
pub(crate) async fn host_rpc_named_typed(
    backend: &Arc<BackendController<ProcessBackend>>,
    method: &str,
    args: Value,
) -> Result<Value, HostRpcError> {
    host_rpc_args_typed(backend, method, args).await
}

async fn host_rpc_args_typed(
    backend: &Arc<BackendController<ProcessBackend>>,
    method: &str,
    args: Value,
) -> Result<Value, HostRpcError> {
) -> Result<(String, String), HostRpcError> {
    let (_, process_backend) = backend
        .host()
        .ok_or_else(|| HostRpcError::transport("desktop backend is not ready"))?;
    let process = process_backend
        .process()
        .ok_or_else(|| HostRpcError::transport("desktop host process is not ready"))?;
    let mut ready_receiver = process.ready_receiver();
    let ready = ready_receiver
        .wait_for(Option::is_some)
        .await
        .map_err(|_| HostRpcError::transport("desktop host readiness channel closed"))?
        .clone()
        .expect("ready receiver settled")
        .map_err(|error| HostRpcError::transport(error.to_string()))?;
    Ok((ready.url, ready.authentication_cookie))
}

pub(crate) async fn host_rpc_typed(
    backend: &Arc<BackendController<ProcessBackend>>,
    method: &str,
    args: Vec<Value>,
) -> Result<Value, HostRpcError> {
    let (base_url, authentication_cookie) = host_ready_metadata(backend).await?;
    let url = format!(
        "{}/api/{method}",
        base_url.trim_end_matches('/'),
        method = method
    );
    let body = json!({
        "type": "client-request",
        "rpcId": uuid::Uuid::new_v4().to_string(),
        "method": method,
        "payload": { "args": args },
    });
    let response = reqwest::Client::new()
        .post(url)
        .header(reqwest::header::COOKIE, authentication_cookie)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|error| {
            HostRpcError::transport(format!("transport failure for {method}: {error}"))
        })?;
    if !response.status().is_success() {
        return Err(HostRpcError::transport(format!(
            "transport failure for {method}: HTTP {}",
            response.status()
        )));
    }
    let envelope: Value = response.json().await.map_err(|error| {
        HostRpcError::transport(format!("invalid response for {method}: {error}"))
    })?;
    let result = envelope.get("result").ok_or_else(|| {
        HostRpcError::transport(format!("invalid response for {method}: missing result"))
    })?;
    if result.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(result.get("value").cloned().unwrap_or(Value::Null))
    } else {
        let error = result.get("error").cloned().unwrap_or_else(|| json!({}));
        Err(HostRpcError {
            code: error
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("gateway/internal")
                .to_owned(),
            message: error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("remote call failed")
                .to_owned(),
            details: error.get("details").cloned().unwrap_or_else(|| json!({})),
        })
    }
}

#[derive(Default)]
struct DesktopCarrierSlots {
    channel: Option<DesktopChannelState>,
    update: Option<DesktopUpdatePresentation>,
}

type DesktopUpdateListener = Box<dyn Fn(DesktopUpdatePresentation) + 'static>;
type DesktopOpenAction = Rc<dyn Fn() -> futures::future::LocalBoxFuture<'static, bool> + 'static>;

/// Shell-owned carrier fanout. It stores only the newest fixed-size update
/// presentation; listener ownership is bounded by live Desktop windows and
/// released through the subscription disposer.
struct ShellDesktopUpdateBridge {
    channels: Option<Rc<dyn DesktopChannelBridge>>,
    presentation: RefCell<DesktopUpdatePresentation>,
    listeners: Rc<RefCell<Vec<(u64, DesktopUpdateListener)>>>,
    next_listener: Cell<u64>,
    open_action: DesktopOpenAction,
}

impl ShellDesktopUpdateBridge {
    fn new(
        channels: Option<Rc<dyn DesktopChannelBridge>>,
        initial: DesktopUpdatePresentation,
        open_action: DesktopOpenAction,
    ) -> Self {
        Self {
            channels,
            presentation: RefCell::new(initial),
            listeners: Rc::new(RefCell::new(Vec::new())),
            next_listener: Cell::new(0),
            open_action,
        }
    }

    fn publish(&self, presentation: DesktopUpdatePresentation) {
        *self.presentation.borrow_mut() = presentation.clone();
        for (_, listener) in self.listeners.borrow().iter() {
            listener(presentation.clone());
        }
    }

    fn publish_channel_configuration(&self, channel: &DesktopChannelState) {
        let mut presentation = self.presentation.borrow().clone();
        presentation.configuration_error = channel.error;
        self.publish(presentation);
    }

    fn open_result(&self) -> futures::future::LocalBoxFuture<'static, bool> {
        (self.open_action)()
    }
}

impl DesktopUpdateBridge for ShellDesktopUpdateBridge {
    fn channels(&self) -> Option<Rc<dyn DesktopChannelBridge>> {
        self.channels.clone()
    }

    fn status(&self) -> BridgeReply<DesktopUpdatePresentation> {
        let presentation = self.presentation.borrow().clone();
        Box::pin(async move { presentation })
    }

    fn open(&self) -> BridgeReply<()> {
        let open = self.open_result();
        Box::pin(async move {
            let _ = open.await;
        })
    }

    fn subscribe(&self, listener: DesktopUpdateListener) -> Unsubscribe {
        let id = self.next_listener.get().saturating_add(1);
        self.next_listener.set(id);
        self.listeners.borrow_mut().push((id, listener));
        let listeners = self.listeners.clone();
        Box::new(move || {
            listeners
                .borrow_mut()
                .retain(|(candidate, _)| *candidate != id);
        })
    }
}

struct DesktopCarrierSubscriptions {
    channel: Option<Unsubscribe>,
    update: Option<Unsubscribe>,
}

impl Drop for DesktopCarrierSubscriptions {
    fn drop(&mut self) {
        if let Some(unsubscribe) = self.channel.take() {
            unsubscribe();
        }
        if let Some(unsubscribe) = self.update.take() {
            unsubscribe();
        }
    }
}

struct FileOperationState {
    kind: FileOperationKind,
    target: String,
    draft: String,
}

enum SettingsOnboardingMount {
    Welcome {
        entity: Entity<WelcomeNotice>,
        _subscription: Subscription,
    },
    DeepSeek {
        entity: Entity<DeepSeekOnboardingDialog>,
        _subscription: Subscription,
    },
}

impl SettingsOnboardingMount {
    fn id(&self) -> &'static str {
        match self {
            Self::Welcome { .. } => "welcome-notice",
            Self::DeepSeek { .. } => "deepseek-official",
        }
    }
}

struct AccountSignInChoice {
    account: Entity<AccountUi>,
}

impl Render for AccountSignInChoice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.account
            .update(cx, |ui, cx| ui.render_shell_overlay(window, cx))
    }
}

struct NativeWelcomeNoticeHost {
    bridge: HostBridge,
    events: mpsc::Sender<HostEvent>,
}

impl WelcomeNoticeHost for NativeWelcomeNoticeHost {
    fn load(&self) {
        self.bridge
            .spawn_rpc("settings/describe", Vec::new(), self.events.clone());
    }

    fn acknowledge(&self, namespace: &str, path: &str, version: &str) -> ModelsReply<bool> {
        let bridge = self.bridge.clone();
        let namespace = namespace.to_owned();
        let path = path.to_owned();
        let version = version.to_owned();
        Box::pin(async move {
            let segments = path
                .split('.')
                .filter(|segment| !segment.is_empty())
                .collect::<Vec<_>>();
            let ops = json!([{ "op": "set", "path": segments, "value": version }]);
            let result = bridge
                .rpc_local("settings/mutate", vec![json!(namespace), ops])
                .await;
            let Ok(value) = result else {
                return false;
            };
            value
                .get("value")
                .and_then(|section| section.get(&path))
                .and_then(Value::as_str)
                == Some(version.as_str())
        })
    }
}

struct NativeCredentialOnboardingHost {
    bridge: HostBridge,
    store: Arc<ModelsSettingsStore>,
    account: Entity<AccountUi>,
    use_api_key: Rc<RefCell<Option<Rc<dyn Fn(&mut Window, &mut App)>>>>,
}

impl CredentialOnboardingHost for NativeCredentialOnboardingHost {
    fn reload_models(&self) {
        let load = self.store.load();
        self.bridge.runtime.spawn(async move {
            load.refresh.await;
            let _ = load.completion.await;
        });
    }

    fn store_credential(
        &self,
        reference: String,
        value: String,
    ) -> ModelsReply<Result<(), String>> {
        let bridge = self.bridge.clone();
        Box::pin(async move {
            bridge
                .rpc_local("credentials/set", vec![json!(reference), json!(value)])
                .await
                .map(|_| ())
                .map_err(|error| error.message)
        })
    }

    fn remove_credential(&self, reference: String) -> ModelsReply<Result<(), String>> {
        let bridge = self.bridge.clone();
        Box::pin(async move {
            bridge
                .rpc_local("credentials/unset", vec![json!(reference)])
                .await
                .map(|_| ())
                .map_err(|error| error.message)
        })
    }

    fn api_key_save_click(&self) {}

    fn sign_in_choice(
        &self,
        _complete: Rc<dyn Fn(&mut App)>,
        use_api_key: Rc<dyn Fn(&mut Window, &mut App)>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<gpui::AnyView> {
        *self.use_api_key.borrow_mut() = Some(use_api_key);
        let account = self.account.clone();
        Some(
            cx.new(move |_| AccountSignInChoice {
                account: account.clone(),
            })
            .into(),
        )
    }
}

/// Owner-retained focus identity for the sidebar More menu. Handles live for
/// the shell and the entry map is retained only for currently registered panels,
/// so pin/unpin churn cannot accumulate stale focus objects.
struct SidebarMoreFocus {
    anchor: FocusHandle,
    browse: FocusHandle,
    create: FocusHandle,
    entries: HashMap<String, EntryFocusHandles>,
}

/// Native occupant identity for the `sidebar.panellist.actions` list slot.
/// The bundled native shell statically mounts entry customization, mirroring
/// the web bundle patch; keeping the registration list explicit makes
/// `has_entry_actions` a reflection of composition rather than a constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SidebarPanelActionsOccupant {
    EntryCustomization,
}
const MANUAL_FILE_WORKSPACE_KEY: &str = "manual";
const UNRESOLVED_FILE_WORKSPACE_KEY: &str = "unresolved";

struct HarnessShell {
    sidebar_open: bool,
    sidebar_state: SidebarState,
    sidebar_panels: Vec<SidebarPanelMetadata>,
    sidebar_panel_actions: Vec<SidebarPanelActionsOccupant>,
    sidebar_more_focus: SidebarMoreFocus,
    sidebar_dispatch: sidebar_shell::Dispatch,
    settings_state: SettingsShellState,
    settings_document: SettingsDocumentState,
    settings_desktop_update: DesktopUpdateView,
    settings_desktop_channel: DesktopChannelSource,
    desktop_channel_bridge: Rc<DesktopChannelFileBridge>,
    desktop_update_bridge: Rc<ShellDesktopUpdateBridge>,
    desktop_channel_menu_open: bool,
    desktop_channel_notice_timer: Option<u64>,
    desktop_update_source: DesktopUpdateSource,
    desktop_carrier_subscriptions: DesktopCarrierSubscriptions,
    settings_nav_scroll: ScrollHandle,
    settings_options_scroll: ScrollHandle,
    settings_dispatch: settings_shell::Dispatch,
    settings_onboarding_registry: settings_shell::SettingsOnboardingRegistry,
    onboarding_mount: Option<SettingsOnboardingMount>,
    onboarding_use_api_key: Rc<RefCell<Option<Rc<dyn Fn(&mut Window, &mut App)>>>>,
    onboarding_api_key_requested: bool,
    settings_sections: settings_composition::SettingsSectionRegistry,
    _settings_section_registrations: Vec<settings_composition::SettingsSectionRegistration>,
    settings_panel_focus: SettingsPanelFocus,
    settings_trigger_focus: FocusHandle,
    settings_previous_focus: Option<FocusHandle>,
    settings_focus_pending: bool,
    host_bridge: HostBridge,
    host_events: mpsc::Sender<HostEvent>,
    host_release_tracker: HostReleaseTracker,
    settings_values: BTreeMap<String, Value>,
    settings_served: BTreeSet<String>,
    settings_loading: bool,
    settings_describe_rerun: bool,
    settings_describe_generation: u64,
    settings_writable: bool,
    settings_error: Option<String>,
    language_menu_open: bool,
    theme_runtime: Arc<ThemeRuntime>,
    appearance_row: Entity<ThemeAppearanceRow>,
    font_settings_group: Entity<FontSettingsGroup>,
    theme_snapshot: ThemeSnapshot,
    default_text_family: String,
    default_code_family: String,
    settings_descriptor_ready: bool,
    permission_directory: PermissionDirectory<String>,
    permission_connection_generation: u64,
    permission_picker: Entity<PermissionPicker>,
    permission_error: Option<String>,
    permission_descriptor_error: Option<String>,
    permission_refresh_after_pending: bool,
    permission_invalidation_pending: Arc<AtomicBool>,
    settings_invalidation_pending: Arc<AtomicBool>,
    models_store: Arc<ModelsSettingsStore>,
    settings_sections: SettingsSectionRegistry,
    settings_account_section: Option<SettingsSectionRegistration>,
    _settings_section_registrations: Vec<SettingsSectionRegistration>,
    _browser_settings_report: BrowserActivationReport,
    account_ui: Entity<AccountUi>,
    account_watch: Option<remote::NativeAccountWatch>,
    notification_client: NotificationClient,
    notice_stack: Entity<NoticeStack>,
    _notice_store_subscription: NoticeSubscription,
    account_state: Option<Value>,
    account_profile: Option<AccountQuery<AccountProfileUi>>,
    account_balance: Option<AccountQuery<AccountBalanceUi>>,
    account_stream_failed: bool,
    account_generation: u64,
    account_detail_generations: HashMap<&'static str, u64>,
    account_opened_attempt: Option<String>,
    account_returned_attempt: Option<String>,
    account_requests: HashMap<&'static str, u64>,
    agent_preset_section_controller: AgentPresetSectionController,
    agent_preset_section: Entity<AgentPresetSectionView>,
    agent_preset_seat_controller: AgentPresetSeatController,
    agent_preset_seat: Entity<AgentPresetSeatView>,
    agent_preset_roster_controller: AgentPresetSettingsController,
    agent_preset_stage: SharedStage,
    agent_preset_current_session: Rc<RefCell<Option<SeatSession>>>,
    agent_preset_developer_tools: AgentPresetSnapshotStore<bool>,
    agent_preset_form: AgentPresetSnapshotStore<PresetFormSnapshot>,
    agent_preset_reconcile_requested: Rc<Cell<u64>>,
    agent_preset_reconcile_running: Rc<Cell<bool>>,
    _agent_preset_section_observation:
        dsh_client_ui_agent_preset::units::u154b::gpui_bind::StoreObservation,
    _agent_preset_seat_observation:
        dsh_client_ui_agent_preset::units::u154b::gpui_bind::StoreObservation,
    _agent_preset_roster_observation:
        dsh_client_ui_agent_preset::units::u154b::gpui_bind::StoreObservation,
    models_section: Entity<NativeModelsSection>,
    browser_settings_report: BrowserActivationReport,
    account_ui: Entity<AccountUi>,
    account_state: Option<Value>,
    account_profile: Option<Value>,
    account_balance: Option<Value>,
    account_requests: HashMap<&'static str, u64>,
    agent_presets: Option<Value>,
    agent_preset_section_controller: AgentPresetSectionController,
    agent_preset_section: Entity<AgentPresetSectionView>,
    agent_preset_form: AgentPresetSnapshotStore<PresetFormSnapshot>,
    _agent_preset_section_observation:
        dsh_client_ui_agent_preset::units::u154b::gpui_bind::StoreObservation,
    plugin_manager_surface: Entity<plugin_manager::PluginManagerSurface>,
    plugin_bundles: Option<Value>,
    remote_connection_probe_started: bool,
    remote_connection_available: bool,
    remote_connection: Option<Arc<RemoteConnectionComposition>>,
    remote_connection_pairing: Arc<std::sync::Mutex<Option<RemoteOutcome<PairingRequestsValue>>>>,
    remote_connection_pairing_task: Option<tokio::task::JoinHandle<()>>,
    remote_connection_clipboard_sender: ClipboardWriteSender,
    remote_connection_clipboard_receiver: ClipboardWriteReceiver,
    _remote_connection_unsubscribers: Vec<Box<dyn Fn() + Send + Sync>>,
    connection_indicator: Option<ConnectionIndicatorState>,
    developer_tools: bool,
    session_log_upload: bool,
    action_cards_enabled: bool,
    sidebar_width: f32,
    last_viewport: f32,
    composer: Entity<ComposerInput>,
    composer_stats_open: ComposerStatsOpen,
    composer_stats_mode: PerformanceUsageMode,
    composer_stats_dispatch: StatsPillDispatch,
    composer_stats_dispatch: StatsPillDispatch,
    context_meter: ContextMeterState,
    context_meter_dispatch: ContextMeterDispatch,
    composer_stats_dispatch: StatsPillDispatch,
    running_clock_active: Cell<bool>,
    workspace_browser: Entity<WorkspaceBrowser>,
    session_rename: Entity<SessionRenameView>,
    right_sidebar: Entity<SidebarRightView>,
    workspace_snapshot: BrowserSnapshot,
    workspace_view_store: WorkspaceViewStore,
    workspace_dirty: bool,
    workspace_notice: Option<String>,
    workspace_notice_generation: u64,
    workspace_notice_timer: Option<Task<()>>,
    session_rename_dialog: Entity<SessionRenameView>,
    archive_confirm_dialog: Entity<SessionArchiveConfirmView>,
    workspace_toast: Entity<WorkspaceToastView>,
    workspace_toast_seq: u64,
    workspace_search_request: u64,
    workspace_invalidation_key: usize,
    workspace_search_cancel: Option<api::CancelToken>,
    directory_picker: LocalDirectoryPicker,
    workspace_action_busy: bool,
    toggle_focus: FocusHandle,
    new_session_focus: FocusHandle,
    terminal_focus: FocusHandle,
    terminal_sidebar: SidebarRightController,
    terminals: Option<Arc<ClientTerminals>>,
    terminal_views: HashMap<(String, String), Arc<TerminalView>>,
    terminal_presentations: HashMap<(String, String), TerminalPresentation>,
    terminal_layouts: HashMap<String, SidebarRightLayout>,
    terminal_watches: HashMap<String, TerminalRosterWatch>,
    terminal_roster_sender: mpsc::Sender<(String, Vec<WebTerminalInfo>)>,
    terminal_roster_receiver: mpsc::Receiver<(String, Vec<WebTerminalInfo>)>,
    terminal_agent_controlled: HashMap<String, BTreeSet<String>>,
    terminal_shells: Vec<HostTerminalShell>,
    terminal_shells_requested: bool,
    terminal_selected_shell: Option<String>,
    terminal_error: Option<String>,
    terminal_scrolls: HashMap<(String, String), ScrollHandle>,
    terminal_pump_started: bool,
    runtime: Entity<ChatRuntime>,
    transcript_list: ListState,
    transcript_limits: ResidencyLimits,
    compaction_interactions: RefCell<BTreeMap<u64, CompactionInteractionState>>,
    compaction_cancellations: RefCell<BTreeMap<(u64, u64), CompactionCancellation>>,
    sidebar_scroll: ScrollHandle,
    _central_effects: CentralWorkflowEffects,
    central_engine: CentralConversationEngine,
    workflow_panels: HashMap<String, Entity<WorkflowRunPanel>>,
    session_id: SessionId,
    pending_navigations: Rc<RefCell<Vec<SubagentAddress>>>,
    files_open: bool,
    files_navigator: Entity<FilesNavigatorView>,
    document_preview: Entity<DocumentPreview>,
    open_target: Entity<OpenTargetButton>,
    open_toast: Entity<OpenInAppToast>,
    open_toast_source: Rc<OpenInAppToastSource>,
    workspace: Option<Arc<WorkspaceBackend>>,
    manual_workspace: Result<Arc<WorkspaceBackend>, String>,
    file_workspace_key: Option<String>,
    file_workspace_generation: u64,
    workspace_error: Option<String>,
    workspace_truncated: bool,
    workspace_status: Option<String>,
    base_entries: Vec<WorkspaceEntry>,
    files_query: String,
    loaded_dirs: BTreeSet<String>,
    scan_generation: u64,
    scan_in_flight: bool,
    scan_pending: bool,
    search_generation: u64,
    search_in_flight: bool,
    pending_search: Option<String>,
    document_generation: u64,
    document_in_flight: bool,
    document_poll_in_flight: bool,
    pending_document_load: bool,
    selected_file: Option<String>,
    preview_definitions: Vec<DocumentPreviewDefinition>,
    active_preview_id: Option<String>,
    preview_tab: TextTabState,
    preview_zoom: ZoomPreference,
    operation: Option<FileOperationState>,
    operation_focus: FocusHandle,
    open_apps: Vec<String>,
    open_path_cell: Rc<RefCell<Option<String>>>,
    open_execute: Execute,
    open_report: Report,
    runtime_handle: tokio::runtime::Handle,
    shortcut_system: shortcuts::ShortcutSystem,
    shortcut_reference: Entity<ReferenceView>,
    shortcut_projection: Option<u64>,
    shortcut_settlements: Vec<(ShortcutWrite, shortcut_ui::SaveResult)>,
    shortcut_open_requested: bool,
    shortcut_recording_acknowledge: bool,
    shortcut_recording_active: bool,
    shortcut_held: BTreeSet<String>,
    _shortcut_registry_unsubscribe: Box<dyn Fn() + Send + Sync>,
    _subscriptions: Vec<Subscription>,
}

type HarnessSectionRender = for<'cx> fn(
    &mut HarnessShell,
    &mut Window,
    &mut Context<'cx, HarnessShell>,
) -> gpui::AnyElement;

fn harness_section_factory(render: HarnessSectionRender) -> SettingsSectionFactory {
    Rc::new(move |host, window, section_cx| {
        let shell = host
            .downcast_mut::<HarnessShell>()
            .expect("settings section factory host is the GPUI shell");
        let cx = section_cx
            .downcast_mut::<Context<'static, HarnessShell>>()
            .expect("settings section factory context is the GPUI shell context");
        render(shell, window, cx)
    })
}

fn localized_section_label(resolve: impl Fn(Locale) -> String + 'static) -> SettingsSectionLabel {
    SettingsSectionLabel::Localized(Rc::new(resolve))
}

fn render_general_settings_section(
    shell: &mut HarnessShell,
    _: &mut Window,
    cx: &mut Context<'_, HarnessShell>,
) -> gpui::AnyElement {
    shell.general_settings_body(cx).into_any_element()
}

fn render_models_settings_section(
    shell: &mut HarnessShell,
    _: &mut Window,
    cx: &mut Context<'_, HarnessShell>,
) -> gpui::AnyElement {
    shell.models_settings_body(cx).into_any_element()
}

fn render_plugins_settings_section(
    shell: &mut HarnessShell,
    _: &mut Window,
    cx: &mut Context<'_, HarnessShell>,
) -> gpui::AnyElement {
    shell.simple_settings_body("plugins", cx).into_any_element()
}

fn render_agent_presets_settings_section(
    shell: &mut HarnessShell,
    window: &mut Window,
    cx: &mut Context<'_, HarnessShell>,
) -> gpui::AnyElement {
    let state = HarnessShell::agent_preset_view_state(
        &shell.agent_preset_section_controller.store().snapshot(),
    );
    shell.agent_preset_section.update(cx, |view, cx| {
        view.update(state, shell.developer_tools, window, cx);
    });
    shell.agent_preset_section.clone().into_any_element()
}

fn render_account_settings_section(
    shell: &mut HarnessShell,
    window: &mut Window,
    cx: &mut Context<'_, HarnessShell>,
) -> gpui::AnyElement {
    shell
        .account_ui
        .update(cx, |ui, cx| ui.render_section(window, cx))
}

fn register_account_settings_section(
    registry: &SettingsSectionRegistry,
) -> SettingsSectionRegistration {
    registry.register(SettingsSectionContribution::new(
        "account",
        -10,
        localized_section_label(|locale| {
            account_copy(locale, "nav").unwrap_or("Account").to_owned()
        }),
        harness_section_factory(render_account_settings_section),
    ))
}

/// Commit the native product assembly's settings sections to the dynamic
/// ledger. Ordering mirrors the web roster exactly, including the Plugins
/// navigation entry between Models and Agent Presets; feature pages remain in
/// their feature-owned renderers behind type-erased factories.
fn register_product_settings_sections(
    registry: &SettingsSectionRegistry,
) -> Vec<SettingsSectionRegistration> {
    vec![
        registry.register(SettingsSectionContribution::new(
            "general",
            0,
            localized_section_label(|locale| {
                settings_shell::copy(locale, "general.nav").to_owned()
            }),
            harness_section_factory(render_general_settings_section),
        )),
        registry.register(SettingsSectionContribution::new(
            "models",
            10,
            localized_section_label(|locale| ModelsCopy(locale).text("nav")),
            harness_section_factory(render_models_settings_section),
        )),
        registry.register(SettingsSectionContribution::new(
            "plugins",
            15,
            localized_section_label(|locale| plugin_copy(locale.code(), "settingsEntry", &[])),
            harness_section_factory(render_plugins_settings_section),
        )),
        registry.register(SettingsSectionContribution::new(
            "agent-presets",
            20,
            localized_section_label(|locale| AgentPresetCopy::new(locale).t("nav").to_string()),
            harness_section_factory(render_agent_presets_settings_section),
        )),
    ]
fn remote_qr_element(value: &str, dark: gpui::Hsla, light: gpui::Hsla) -> gpui::AnyElement {
    let modules = qr::encode_qr_modules(value).unwrap_or_default();
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let size = bounds.size.width.min(bounds.size.height);
            window.paint_quad(gpui::fill(
                gpui::Bounds::new(bounds.origin, gpui::size(size, size)),
                light,
            ));
            if modules.is_empty() {
                return;
            }
            let count = modules.len() as f32;
            let quiet = 4.0;
            let cell = f32::from(size) / (count + quiet * 2.0);
            for (row_index, row) in modules.iter().enumerate() {
                let mut column = 0usize;
                while column < row.len() {
                    if !row[column] {
                        column += 1;
                        continue;
                    }
                    let start = column;
                    while column < row.len() && row[column] {
                        column += 1;
                    }
                    window.paint_quad(gpui::fill(
                        gpui::Bounds::new(
                            gpui::point(
                                bounds.origin.x + px(cell * (start as f32 + quiet)),
                                bounds.origin.y + px(cell * (row_index as f32 + quiet)),
                            ),
                            gpui::size(px(cell * (column - start) as f32), px(cell)),
                        ),
                        dark,
                    ));
                }
            }
        },
    )
    .size(px(240.0))
    .flex_none()
    .into_any_element()
impl Drop for HarnessShell {
    fn drop(&mut self) {
        self.settings_desktop_channel.dispose();
        self.desktop_update_source.dispose();
    }
fn register_settings_sections(
    registry: &settings_composition::SettingsSectionRegistry,
) -> Vec<settings_composition::SettingsSectionRegistration> {
    use settings_composition::{
        SettingsSectionContribution, SettingsSectionFactory, SettingsSectionIcon,
        SettingsSectionLabel,
    };

    fn section_context<'a>(
        host: &'a mut dyn std::any::Any,
        cx: &'a mut dyn std::any::Any,
    ) -> (&'a mut HarnessShell, &'a mut Context<'static, HarnessShell>) {
        let shell = host
            .downcast_mut::<HarnessShell>()
            .expect("settings section host type");
        let cx = cx
            .downcast_mut::<Context<'static, HarnessShell>>()
            .expect("settings section context type");
        (shell, cx)
    }

    let simple_factory = |id: &'static str| -> SettingsSectionFactory {
        Rc::new(move |host, _window, cx| {
            let (shell, cx) = section_context(host, cx);
            shell.simple_settings_body(id, cx).into_any_element()
        })
    };
    let localized = |key: &'static str| {
        SettingsSectionLabel::Localized(Rc::new(move |locale| {
            settings_shell::copy(locale, key).to_owned()
        }))
    };
    let account_label = SettingsSectionLabel::Localized(Rc::new(|locale| {
        account_copy(locale, "nav").unwrap_or("Account").to_owned()
    }));
    let models_label =
        SettingsSectionLabel::Localized(Rc::new(|locale| ModelsCopy(locale).text("nav")));
    let presets_label = SettingsSectionLabel::Localized(Rc::new(|locale| {
        AgentPresetCopy::new(locale).t("nav").to_string()
    }));
    let plugins_label = SettingsSectionLabel::Localized(Rc::new(|locale| {
        plugin_copy(locale.code(), "settingsEntry", &[])
    }));

    vec![
        registry.register(
            SettingsSectionContribution::new(
                "account",
                -10,
                account_label,
                Rc::new(|host, window, cx| {
                    let (shell, cx) = section_context(host, cx);
                    shell
                        .account_ui
                        .update(cx, |ui, cx| ui.render_section(window, cx))
                }),
            )
            .icon(SettingsSectionIcon::Glyph("user-outline")),
        ),
        registry.register(
            SettingsSectionContribution::new(
                "general",
                0,
                localized("general.nav"),
                Rc::new(|host, _window, cx| {
                    let (shell, cx) = section_context(host, cx);
                    shell.general_settings_body(cx).into_any_element()
                }),
            )
            .icon(SettingsSectionIcon::Glyph("settings-outline")),
        ),
        registry.register(
            SettingsSectionContribution::new(
                "models",
                10,
                models_label,
                Rc::new(|host, _window, cx| {
                    let (shell, cx) = section_context(host, cx);
                    shell.models_settings_body(cx).into_any_element()
                }),
            )
            .icon(SettingsSectionIcon::Glyph("data-outline")),
        ),
        registry.register(
            SettingsSectionContribution::new(
                "agent-presets",
                20,
                presets_label,
                Rc::new(|host, window, cx| {
                    let (shell, cx) = section_context(host, cx);
                    shell.agent_presets_settings_body(window, cx)
                }),
            )
            .icon(SettingsSectionIcon::Glyph("agent-preset-outline")),
        ),
        registry.register(
            SettingsSectionContribution::new(
                "plugins",
                30,
                plugins_label,
                simple_factory("plugins"),
            )
            .icon(SettingsSectionIcon::Glyph("personalization-outline")),
        ),
    ]
}

impl HarnessShell {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        runtime: Entity<ChatRuntime>,
        host_bridge: HostBridge,
    ) -> Self {
        let runtime_handle = host_bridge.runtime.clone();
        let appearance = cx.observe_window_appearance(window, |this, window, cx| {
            let system = appearance_from_window(window.appearance());
            this.theme_runtime.set_system_dark(system.is_dark());
            cx.update_global::<Theme, _>(|theme, _| theme.set_system_appearance(system));
            cx.notify();
        });
        let composer = cx.new(|cx| {
            ComposerInput::new(
                Draft::new(""),
                cx.t(ns::CONVERSATION, "placeholder.hero"),
                cx,
            )
        });
        let composer_focus = composer.read(cx).focus_handle(cx);
        window.focus(&composer_focus);
        let composer_events = cx.subscribe(&composer, |this, input, event, cx| {
            if matches!(event, ComposerInputEvent::Submit { .. }) {
                this.submit_composer(cx);
                input.update(cx, |input, cx| {
                    input.set_draft(Draft::new(""), cx);
                    input.set_placeholder(cx.t(ns::CONVERSATION, "placeholder.default"), cx);
                });
            }
        });
        let workspace_snapshot = BrowserSnapshot {
            wide: true,
            ..BrowserSnapshot::default()
        };
        let workspace_browser = cx.new(|cx| WorkspaceBrowser::new(workspace_snapshot.clone(), cx));
        let workspace_view_store = WorkspaceViewStore::new();
        let workspace_snapshot = BrowserSnapshot {
            wide: true,
            group_by: SessionGroupBy::Workspace,
            order_by: workspace_view_store.state().order_by,
            archived_filter: workspace_view_store.state().archived_filter,
            directory_flow_available: true,
            search_result_limit: api::SESSION_SEARCH_RESULT_LIMIT,
            ..BrowserSnapshot::default()
        };
        let workspace_browser = cx.new(|cx| WorkspaceBrowser::new(workspace_snapshot.clone(), cx));
        let session_rename = cx
            .new(|cx| SessionRenameView::new(workspace_copy(cx.global::<Catalog>().locale()), cx));
        let mut right_controller = SidebarRightController::new("local-session");
        right_controller.hide();
        let right_sidebar = cx.new(|_| SidebarRightView::new(right_controller));
        let runtime_subscription = cx.observe(&runtime, |this, runtime, cx| {
            let (projections, central_events) = runtime.update(cx, |runtime, _| {
                (runtime.composer_projections, runtime.take_central_events())
            });
            if let Some(events) = central_events
                && let Err(error) = this.central_engine.replace_window(events)
            {
                eprintln!("dsh-gpui: conversation engine rejected window: {error}");
            }
            this.context_meter
                .update(projections.context_pressure, projections.context_breakdown);
            cx.notify();
        });
        let right_sidebar = cx.new(|_| {
            let mut view = SidebarRightView::new(right_controller);
            view.render_body = Some(sidebar_right_body);
            view
        });
        let runtime_subscription = cx.observe(&runtime, |_, _, cx| cx.notify());
        let terminal_shutdown = cx.on_app_quit(|this, _| {
            for presentation in this.terminal_presentations.values_mut() {
                presentation.unmount();
            }
            async move {}
        });
        let workspace_events = cx.subscribe(&workspace_browser, |this, _, event, cx| {
            this.handle_workspace_browser_event(event.clone(), cx);
            cx.notify();
        });
        let overlay_copy = workspace_copy(
            cx.try_global::<Catalog>()
                .map_or(Locale::En, |catalog| catalog.locale()),
        );
        let session_rename_dialog = cx.new(|cx| SessionRenameView::new(overlay_copy, cx));
        let session_rename_events = cx.subscribe(&session_rename_dialog, |this, _, event, cx| {
            match event {
                SessionRenameEvent::RenameRequested { session_id, title } => {
                    this.confirm_session_rename(session_id, title, cx);
                }
                SessionRenameEvent::Settled => {
                    this.session_rename_dialog
                        .update(cx, |dialog, cx| dialog.settle(cx));
                }
            }
            cx.notify();
        });
        let archive_confirm_dialog = cx.new(|cx| SessionArchiveConfirmView::new(overlay_copy, cx));
        let archive_confirm_events = cx.subscribe(&archive_confirm_dialog, |this, _, event, cx| {
            match event {
                ArchiveConfirmEvent::StopAndArchiveRequested { session_id } => {
                    this.stop_and_archive_session(session_id, cx);
                }
                ArchiveConfirmEvent::Settled => {
                    this.archive_confirm_dialog
                        .update(cx, |dialog, cx| dialog.settle(cx));
                }
            }
            cx.notify();
        });
        let workspace_toast = cx.new(|cx| WorkspaceToastView::new(overlay_copy, cx));
        let workspace_toast_events = cx.subscribe(&workspace_toast, |this, _, event, cx| {
            match event {
                WorkspaceToastEvent::Done => {
                    this.workspace_toast
                        .update(cx, |toast, cx| toast.dismiss(cx));
                }
                WorkspaceToastEvent::Action { action, session_id } => {
                    this.workspace_toast
                        .update(cx, |toast, cx| toast.dismiss(cx));
                    match action {
                        ToastActionId::UndoArchive => {
                            if let Some(session_id) = session_id {
                                this.unarchive_workspace_session(session_id, cx);
                            }
                        }
                        ToastActionId::ShowArchived => {
                            this.workspace_view_store
                                .set_archived_filter(ArchivedFilter::Show);
                            this.publish_workspace_snapshot(cx);
                        }
                        ToastActionId::OpenForkSource => {
                            if let Some(session_id) = session_id {
                                this.open_session_or_archived_notice(session_id, cx);
                            }
                        }
                    }
                }
                WorkspaceBrowserEvent::AddWorkspace => this.add_workspace(cx),
                WorkspaceBrowserEvent::ArchivedSessionRequested(_) => {
                    let locale = cx
                        .try_global::<Catalog>()
                        .map_or(Locale::En, |catalog| catalog.locale());
                    let message = workspace_copy(locale)
                        .t("toast.archivedNotOpenable")
                        .to_string();
                    this.show_workspace_notice(message, cx);
                }
                WorkspaceBrowserEvent::ClearSearch => this.search_workspace_sessions("", cx),
                WorkspaceBrowserEvent::OpenSession(session) => {
                    this.select_workspace_session(session, cx);
                }
                WorkspaceBrowserEvent::NotifyArchivedNotOpenable => {}
                WorkspaceBrowserEvent::SetGroupExpanded { key, expanded } => {
                    this.workspace_view_store
                        .set_group_expanded(key.clone(), *expanded);
                    this.sync_workspace_sessions(cx);
                }
                WorkspaceBrowserEvent::SetSessionOrder { account_key, order } => {
                    this.set_workspace_session_order(account_key, order, cx);
                }
                WorkspaceBrowserEvent::InsertWorkspaceBefore {
                    workspace_id,
                    anchor,
                } => {
                    this.move_workspace(workspace_id, anchor.as_deref(), cx);
                }
                WorkspaceBrowserEvent::StartSession(workspace_id) => {
                    this.start_workspace_session(workspace_id.clone(), cx);
                }
                WorkspaceBrowserEvent::RequestSearch => {}
                WorkspaceBrowserEvent::RequestAddWorkspace => this.add_workspace(cx),
                WorkspaceBrowserEvent::CloseAddWorkspace => {}
                WorkspaceBrowserEvent::ExpandSidebar => {
                    this.sidebar_open = true;
                    this.sidebar_state.collapsed = false;
                }
                WorkspaceBrowserEvent::RemoteSearchRequested(query) => {
                    this.search_workspace_sessions(query, cx);
                }
                WorkspaceBrowserEvent::UnarchiveSession(session_id) => {
                    this.unarchive_workspace_session(session_id, cx);
                }
                WorkspaceBrowserEvent::ArchiveSession(session_id) => {
                    this.archive_workspace_session(session_id, false, cx);
                }
                WorkspaceBrowserEvent::PinSession(session_id) => {
                    this.pin_workspace_session(session_id, true, cx);
                }
                WorkspaceBrowserEvent::UnpinSession(session_id) => {
                    this.pin_workspace_session(session_id, false, cx);
                }
                WorkspaceBrowserEvent::RenameSessionRequest {
                    session_id,
                    current_title,
                } => {
                    this.rename_workspace_session(session_id, current_title, cx);
                }
                WorkspaceBrowserEvent::SetGroupBy(mode) => {
                    this.workspace_view_store.set_group_by(*mode);
                    this.sync_workspace_sessions(cx);
                }
                WorkspaceBrowserEvent::SetOrderBy(mode) => {
                    this.set_workspace_order_by(*mode, cx);
                }
                WorkspaceBrowserEvent::SetArchivedFilter(filter) => {
                    this.workspace_view_store.set_archived_filter(*filter);
                    this.sync_workspace_sessions(cx);
                }
                WorkspaceBrowserEvent::RetainAccountKeys(keys) => {
                    this.workspace_view_store.retain_account_keys(keys);
                }
                WorkspaceBrowserEvent::SyncSessionOrders(orders) => {
                    this.workspace_view_store.sync_session_orders(orders);
                    this.sync_workspace_sessions(cx);
                }
            }
            cx.notify();
        });
        let rename_events = cx.subscribe(&session_rename, |this, dialog, event, cx| {
            match event {
                SessionRenameEvent::RenameRequested { session_id, title } => {
                    this.perform_session_rename(dialog.clone(), session_id, title, cx);
                }
                SessionRenameEvent::Settled => {
                    dialog.update(cx, |dialog, cx| dialog.settle(cx));
                }
            }
            cx.notify();
        });
        let registry = DefinitionRegistry::new();
        let central_effects = register_central_definitions(&registry)
            .expect("central workflow definitions register once");
        let central_engine = CentralConversationEngine::new(registry);

        let entity = cx.entity();
        let sidebar_entity = entity.clone();
        let sidebar_dispatch: sidebar_shell::Dispatch = Rc::new(move |action, window, cx| {
            let _ = sidebar_entity.update(cx, |this, cx| {
                this.handle_sidebar_action(action, window, cx)
            });
        });
        let stats_entity = entity.clone();
        let composer_stats_dispatch: StatsPillDispatch = Rc::new(move |gesture, _window, cx| {
            let _ = stats_entity.update(cx, |this, cx| {
                stats_pills::apply_stats_pill_gesture(&mut this.composer_stats_open, gesture);
                cx.notify();
            });
        });
        let stats_entity = entity.clone();
        let composer_stats_dispatch: StatsPillDispatch = Rc::new(move |gesture, _window, cx| {
            let _ = stats_entity.update(cx, |this, cx| {
                apply_stats_pill_gesture(&mut this.composer_stats_open, gesture);
                cx.notify();
            });
        });
        let meter_entity = entity.clone();
        let context_meter_dispatch: ContextMeterDispatch = Rc::new(move |gesture, _window, cx| {
            let _ = meter_entity.update(cx, |this, cx| {
                match gesture {
                    ContextMeterGesture::Toggle => this.context_meter.toggle(),
                    ContextMeterGesture::Close => this.context_meter.close(),
                }
                cx.notify();
            });
        });
        let settings_entity = entity;
        let settings_dispatch: settings_shell::Dispatch = Rc::new(move |gesture, window, cx| {
            let _ = settings_entity.update(cx, |this, cx| {
                this.handle_settings_gesture(gesture, window, cx)
            });
        });
        let stats_entity = cx.entity();
        let composer_stats_dispatch: StatsPillDispatch = Rc::new(move |gesture, _window, cx| {
            let _ = stats_entity.update(cx, |this, cx| {
                apply_stats_pill_gesture(&mut this.composer_stats_open, gesture);
                cx.notify();
            });
        });
        let locale = cx.global::<Catalog>().locale();

        let agent_preset_remote = NativeAgentPresetsRemote::new(host_bridge.clone());
        let agent_preset_form = AgentPresetSnapshotStore::new(PresetFormSnapshot {
            status: ConfigFormStatus::Loading,
            writable: false,
            revision: None,
        });
        let agent_preset_revision_form = agent_preset_form.clone();
        let agent_preset_settings = NativeSettingsUpdateRemote::new(
            host_bridge.clone(),
            Rc::new(move |namespace, revision| {
                if namespace == AGENT_PRESET_SETTINGS_NS {
                    agent_preset_revision_form.update(|form| {
                        form.revision = Some(revision);
                    });
                }
            }),
        );
        let agent_preset_developer_tools = AgentPresetSnapshotStore::new(false);
        let agent_preset_copy =
            Rc::new(dsh_client_ui_agent_preset::units::u154b::AgentPresetCopy { locale });
        let agent_preset_section_controller = AgentPresetSectionController::new(
            agent_preset_remote.clone(),
            agent_preset_settings,
            Rc::new(agent_preset_form.clone()),
            agent_preset_copy,
        );
        let agent_preset_current_session = Rc::new(RefCell::new(None::<SeatSession>));
        let agent_preset_stage: SharedStage = Rc::new(RefCell::new(AgentPresetStage::default()));
        let agent_preset_seat_controller = AgentPresetSeatController::new(
            agent_preset_remote.clone(),
            {
                let current = agent_preset_current_session.clone();
                Rc::new(move || current.borrow().clone())
            },
            agent_preset_stage.clone(),
        );
        let agent_preset_roster_controller =
            AgentPresetSettingsController::new(agent_preset_remote.clone());
        let shell_for_creator = cx.entity();
        let start_creator_draft = {
            Rc::new(move |_: &mut Window, cx: &mut App| {
                let _ = shell_for_creator.update(cx, |this, cx| {
                    this.start_creator_session(cx);
                });
            }) as dsh_client_ui_agent_preset::units::u154a::Action
        };
        let agent_preset_seat_actions = {
            let load = {
                let controller = agent_preset_seat_controller.clone();
                Rc::new(move |_: &mut Window, cx: &mut App| {
                    let controller = controller.clone();
                    cx.spawn(async move |_| {
                        controller.load().await;
                    })
                    .detach();
                }) as dsh_client_ui_agent_preset::units::u154a::Action
            };
            let select = {
                let controller = agent_preset_seat_controller.clone();
                let analytics_bridge = host_bridge.clone();
                let coding_tools = agent_preset_developer_tools.clone();
                let current_session = agent_preset_current_session.clone();
                Rc::new(move |id: &str, _: &mut Window, cx: &mut App| {
                    let controller = controller.clone();
                    let analytics_bridge = analytics_bridge.clone();
                    let coding_tools = coding_tools.clone();
                    let current_session = current_session.clone();
                    let id = id.to_owned();
                    cx.spawn(async move |_| {
                        let bound = current_session.borrow().is_some();
                        let from = controller.store().snapshot().current.clone();
                        let outcome = controller.select(&id).await;
                        use dsh_client_ui_agent_preset::units::u154b::analytics::{
                            AnalyticsMode, analytics_mode,
                        };
                        let accepted = matches!(outcome, AgentPresetApplyOutcome::Applied)
                            || (matches!(outcome, AgentPresetApplyOutcome::Staged) && !bound);
                        let (Some(switch_from), Some(switch_to)) =
                            (analytics_mode(&from), analytics_mode(&id))
                        else {
                            return;
                        };
                        if !accepted
                            || switch_to == AnalyticsMode::Other
                            || switch_from == switch_to
                        {
                            return;
                        }
                        let event = json!({
                            "eventName": "agent_preset_switch",
                            "timestamp": chrono::Utc::now().timestamp_millis(),
                            "attributes": {
                                "switch_from": switch_from.as_str(),
                                "switch_to": switch_to.as_str(),
                                "code_work_view_enabled": *coding_tools.snapshot(),
                            },
                        });
                        let _ = analytics_bridge
                            .rpc_local_object("productAnalytics/report", json!({ "event": event }))
                            .await;
                    })
                    .detach();
                }) as dsh_client_ui_agent_preset::units::u154a::IdAction
            };
            let dismiss_refusal = {
                let controller = agent_preset_seat_controller.clone();
                Rc::new(
                    move |_: &dsh_client_ui_agent_preset::units::u154a::model::SeatError,
                          _: &mut Window,
                          _: &mut App| {
                        if let Some(error) = controller.store().snapshot().error.clone() {
                            controller.dismiss_refusal(&error);
                        }
                    },
                )
            };
            let introduced = {
                let controller = agent_preset_seat_controller.clone();
                Rc::new(move |_: &mut Window, _: &mut App| {
                    controller.introduced();
                }) as dsh_client_ui_agent_preset::units::u154a::Action
            };
            SeatActions {
                load,
                select,
                dismiss_refusal,
                introduced,
            }
        };
        let agent_preset_seat = cx.new(|cx| {
            AgentPresetSeatView::new(
                AgentPresetCopy::new(locale),
                agent_preset_seat_actions,
                window,
                cx,
            )
        });
        {
            let roster = agent_preset_roster_controller.clone();
            cx.spawn(async move |_| roster.load().await).detach();
        }
        let agent_preset_actions = {
            let controller = agent_preset_section_controller.clone();
            let load = {
                let controller = controller.clone();
                Rc::new(move |_: &mut Window, cx: &mut App| {
                    let controller = controller.clone();
                    cx.spawn(async move |_| {
                        controller.load().await;
                    })
                    .detach();
                }) as dsh_client_ui_agent_preset::units::u154a::Action
            };
            let view = {
                let controller = controller.clone();
                Rc::new(move |id: &str, _: &mut Window, cx: &mut App| {
                    let controller = controller.clone();
                    let id = id.to_owned();
                    cx.spawn(async move |_| {
                        controller.view(&id).await;
                    })
                    .detach();
                }) as dsh_client_ui_agent_preset::units::u154a::IdAction
            };
            let close_view = {
                let controller = controller.clone();
                Rc::new(move |_: &mut Window, _: &mut App| {
                    controller.close_view();
                }) as dsh_client_ui_agent_preset::units::u154a::Action
            };
            let make_default = {
                let controller = controller.clone();
                let seat = agent_preset_seat_controller.clone();
                let roster = agent_preset_roster_controller.clone();
                let form = agent_preset_form.clone();
                Rc::new(move |id: &str, _: &mut Window, cx: &mut App| {
                    let controller = controller.clone();
                    let seat = seat.clone();
                    let roster = roster.clone();
                    let form = form.clone();
                    let id = id.to_owned();
                    cx.spawn(async move |_| {
                        let sync = seat.blank_session_id().map(|expected| {
                            Rc::new(move |selected: String| {
                                let seat = seat.clone();
                                let expected = expected.clone();
                                async move { seat.sync_blank_session(&expected, &selected).await }
                                    .boxed_local()
                            })
                                as dsh_client_ui_agent_preset::units::u154b::section_store::BlankSessionSync
                        });
                        let revision = form.snapshot().revision;
                        controller.make_default(&id, sync).await;
                        // The oracle's settings-document invalidation refreshes
                        // every roster surface after the write; this transport has
                        // no document event, so the committed revision is the signal.
                        if form.snapshot().revision != revision {
                            seat.load().await;
                            roster.load().await;
                        }
                    })
                    .detach();
                }) as dsh_client_ui_agent_preset::units::u154a::IdAction
            };
            let close_settings = {
                let dispatch = settings_dispatch.clone();
                Rc::new(move |window: &mut Window, cx: &mut App| {
                    dispatch(settings_shell::Gesture::Close, window, cx);
                }) as dsh_client_ui_agent_preset::units::u154a::Action
            };
            SectionActions {
                load,
                view,
                close_view,
                make_default,
                start_creator_draft: Some(start_creator_draft),
                close_settings,
            }
        };
        let agent_preset_section = cx.new(|cx| {
            AgentPresetSectionView::new(
                AgentPresetCopy::new(locale),
                agent_preset_actions,
                window,
                cx,
            )
        });
        let agent_preset_section_observation =
            dsh_client_ui_agent_preset::units::u154b::gpui_bind::observe_store(
                agent_preset_section_controller.store(),
                cx,
            );
        let agent_preset_seat_observation =
            dsh_client_ui_agent_preset::units::u154b::gpui_bind::observe_store(
                agent_preset_seat_controller.store(),
                cx,
            );
        let agent_preset_roster_observation =
            dsh_client_ui_agent_preset::units::u154b::gpui_bind::observe_store(
                &agent_preset_roster_controller.store,
                cx,
            );
        let account_ui = cx.new(|_| AccountUi::new(locale, false));
        let account_events = cx.subscribe(&account_ui, |this, _, command, cx| {
            this.handle_account_command(command.clone(), cx);
        });
        let notification_locale = Arc::new(std::sync::Mutex::new(locale.code().to_owned()));
        let notification_remote = Arc::new(NativeNotificationRemote {
            bridge: host_bridge.clone(),
            locale: notification_locale,
        });
        let notification_client = create_notification_client(
            notification_remote,
            locale.code(),
            Arc::new(|| ABSENT_POLL_INTERVAL_MS),
            runtime_handle.clone(),
        );
        let notice_events_sender = host_events.clone();
        let notice_store_subscription =
            notification_client.notices.subscribe(Arc::new(move || {
                let _ = notice_events_sender.send(HostEvent {
                    method: "account/notifications-updated",
                    result: Ok(Value::Null),
                });
            }));
        let notice_stack = cx.new(|_| {
            NoticeStack::new(
                account_notifications::Controller::new(locale.code().to_owned()),
                locale,
            )
        });
        let notice_events = cx.subscribe(&notice_stack, |this, _, interaction, cx| {
            notice_interaction(&this.notification_client.lifecycle, interaction);
            if interaction.event == account_notifications::Event::CtaClicked {
                this.settings_state.open();
                this.settings_state.select("account".to_owned());
                this.refresh_account_data(cx);
            }
            cx.notify();
        });
        let launcher_notices = notice_stack.clone();
        account_ui.update(cx, |ui, cx| {
            ui.set_notifications(
                Box::new(move |_| launcher_notices.clone().into_any_element()),
                cx,
            );
        });
        let models_store = ModelsSettingsStore::new(
            NativeModelsHost::new(host_bridge.clone()),
            NativeSettingsSchema::new(),
        );
        let settings_sections = SettingsSectionRegistry::new();
        let settings_section_registrations = register_product_settings_sections(&settings_sections);

        let manual_workspace = WorkspaceBackend::current();
        let (workspace, workspace_error) = match &manual_workspace {
            Ok(workspace) => (Some(workspace.clone()), None),
            Err(error) => (None, Some(error.clone())),
        let models_section = cx.new(|cx| NativeModelsSection::new(host_bridge.clone(), window, cx));
        let browser_settings_report = activate_static_settings_manifest();

        let (workspace, workspace_error) = match WorkspaceBackend::current() {
            Ok(workspace) => (Some(workspace), None),
            Err(error) => (None, Some(error)),
        };
        let files_navigator =
            cx.new(|cx| FilesNavigatorView::new(FilesController::new(Vec::new()), cx));
        let document_preview = cx.new(|cx| DocumentPreview::new(locale, cx));
        let open_toast_source = OpenInAppToastSource::new(false);
        let open_toast = cx.new(|_| OpenInAppToast::new(open_toast_source.clone()));
        let open_path_cell = Rc::new(RefCell::new(None::<String>));
        let execute = {
            let handle = runtime_handle.clone();
            let open_path_cell = open_path_cell.clone();
            Rc::new(move |operation: OpenTargetOperation| {
                let path = open_path_cell.borrow().clone();
                let handle = handle.clone();
                Box::pin(async move {
                    let Some(path) = path else {
                        return OpenInAppOutcome::Failed(OpenInAppPathFailure::OpenError);
                    };
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    handle.spawn(async move {
                        let outcome = open_target_path(&path, operation).await;
                        let _ = tx.send(outcome);
                    });
                    rx.await
                        .unwrap_or(OpenInAppOutcome::Failed(OpenInAppPathFailure::OpenError))
                }) as futures::future::LocalBoxFuture<'static, OpenInAppOutcome>
            })
        };
        let report = {
            let source = open_toast_source.clone();
            Rc::new(move |outcome: OpenInAppOutcome| source.report(outcome))
        };
        let open_target = cx.new(|_| {
            OpenTargetButton::new(OpenTargetSpec {
                kind: OpenTargetKind::Directory,
                applications: Vec::new(),
                default_id: None,
                failed: false,
                busy: false,
                loading: true,
                prominent: false,
                shortcut_keys: None,
                execute: execute.clone(),
                report: report.clone(),
                refresh: None,
            })
        });
        let files_events = cx.observe(&files_navigator, |this, navigator, cx| {
            this.navigator_changed(navigator, cx);
        });
        let document_events = cx.subscribe(&document_preview, |this, _, event, cx| {
            this.document_event(event, cx);
        });

        let language = locale.code();
        let sidebar_panels = vec![
            SidebarPanelMetadata {
                id: "plugins".into(),
                order: 0,
                label: plugin_copy(language, "panel", &[]),
                icon_glyph: "personalization-outline",
                trailing_badge: None,
            },
            SidebarPanelMetadata {
                id: "schedules".into(),
                order: 10,
                label: ScheduleCopy::manager(language).template("panel").to_owned(),
                icon_glyph: "clock-outline",
                trailing_badge: None,
            },
        ];
        let sidebar_panel_actions = vec![SidebarPanelActionsOccupant::EntryCustomization];
        let sidebar_open = f32::from(window.viewport_size().width) >= layout::SIDEBAR_AUTO_COLLAPSE;
        let mut sidebar_state = SidebarState::default();
        sidebar_state.collapsed = !sidebar_open;
        sidebar_state.width = layout::SIDEBAR_DEFAULT;
        sidebar_state.has_entry_actions = !sidebar_panel_actions.is_empty();
        let mut sidebar_more_focus = SidebarMoreFocus {
            anchor: cx.focus_handle(),
            browse: cx.focus_handle(),
            create: cx.focus_handle(),
            entries: HashMap::new(),
        };
        for panel in &sidebar_panels {
            if panel.id != sidebar_shell::FIXED_PANEL_ID {
                sidebar_more_focus.entries.insert(
                    panel.id.clone(),
                    EntryFocusHandles {
                        row: cx.focus_handle(),
                        pin: cx.focus_handle(),
                    },
                );
            }
        }
        let (host_events, host_rx) = mpsc::channel();
        let (shortcut_registry, shortcut_copy) =
            shortcuts::create_registry(locale, host_events.clone());
        let shortcut_persistence =
            shortcuts::create_persistence(Arc::clone(&shortcut_registry), host_events.clone());
        let registry_events = host_events.clone();
        let shortcut_registry_unsubscribe = shortcut_registry.subscribe(Box::new(move || {
            let _ = registry_events.send(HostEvent {
                method: "shortcuts/changed",
                result: Ok(Value::Null),
            });
        }));
        let shortcut_platform = shortcut_registry.platform;
        let describe = Rc::new(move |chord: &shortcut_ui::Chord| {
            shortcuts::describe_chord(chord, shortcut_platform)
        });
        let validate_registry = Arc::clone(&shortcut_registry);
        let validate = Rc::new(move |id: &str, chord: &shortcut_ui::Chord| {
            let (issue, mut conflicts) = shortcuts::validate_chord(&validate_registry, chord);
            conflicts.retain(|conflict| conflict != id);
            (issue, conflicts)
        });
        let recording_events = host_events.clone();
        let recording_hook: Rc<dyn Fn(bool)> = Rc::new(move |active| {
            let _ = recording_events.send(HostEvent {
                method: "shortcuts/recording",
                result: Ok(Value::Bool(active)),
            });
        });
        let shortcut_reference = cx.new(|cx| {
            let mut reference = ReferenceView::new(
                locale,
                shortcuts::ui_platform(shortcut_registry.platform),
                Rc::new(gpui_key_identity),
                describe,
                validate,
                cx,
            );
            reference.set_recording_hook(recording_hook);
            reference
        });
        let shortcut_write_events = cx.subscribe(&shortcut_reference, |this, _, event, cx| {
            this.handle_shortcut_write(event.write.clone(), cx);
        });
        {
            let persistence = Arc::clone(&shortcut_persistence);
            runtime_handle.spawn(async move {
                persistence.read_current().await;
            });
        }
        let shortcut_system = shortcuts::ShortcutSystem {
            registry: shortcut_registry,
            persistence: shortcut_persistence,
            copy: shortcut_copy,
        };
        let (terminal_roster_sender, terminal_roster_receiver) = mpsc::channel();
        let mut settings_onboarding_registry =
            settings_shell::SettingsOnboardingRegistry::default();
        settings_onboarding_registry.register("welcome-notice", -100);
        settings_onboarding_registry.register("deepseek-official", 0);
        let onboarding_use_api_key = Rc::new(RefCell::new(None));
        let (shortcut_registry, shortcut_copy) =
            shortcuts::create_registry(locale, host_events.clone());
        let shortcut_persistence =
            shortcuts::create_persistence(Arc::clone(&shortcut_registry), host_events.clone());
        let registry_events = host_events.clone();
        let shortcut_registry_unsubscribe = shortcut_registry.subscribe(Box::new(move || {
            let _ = registry_events.send(HostEvent {
                method: "shortcuts/changed",
                result: Ok(Value::Null),
            });
        }));
        {
            let persistence = Arc::clone(&shortcut_persistence);
            runtime_handle.spawn(async move {
                persistence.read_current().await;
            });
        }
        let shortcut_system = shortcuts::ShortcutSystem {
            registry: shortcut_registry,
            persistence: shortcut_persistence,
            copy: shortcut_copy,
        };
        let plugin_manager_surface = cx.new(|cx| {
            plugin_manager::PluginManagerSurface::new(
                host_bridge.clone(),
                locale,
                f32::from(window.viewport_size().width),
                window,
                cx,
            )
        });
        let (remote_connection_clipboard_sender, remote_connection_clipboard_receiver) =
            mpsc::channel();
        let theme_runtime = ThemeRuntime::new(
            None,
            matches!(
                appearance_from_window(window.appearance()),
                Appearance::Dark
            ),
            None,
        );
        let appearance_row =
            cx.new(|cx| ThemeAppearanceRow::new(theme_runtime.clone(), locale.code(), cx));
        let font_settings_group =
            cx.new(|cx| FontSettingsGroup::new(theme_runtime.clone(), locale.code(), window, cx));
        let appearance_events = cx.observe(&appearance_row, |this, _, cx| {
            this.theme_rows_changed(cx);
        });
        let font_events = cx.observe(&font_settings_group, |this, _, cx| {
            this.theme_rows_changed(cx);
        });
        let theme_snapshot = theme_runtime.snapshot();
        let default_text_family = cx.theme().typography.text_family.to_string();
        let default_code_family = cx.theme().typography.code_family.to_string();
        let permission_invalidation_pending = Arc::new(AtomicBool::new(false));
        let settings_invalidation_pending = Arc::new(AtomicBool::new(false));
        start_permission_event_listener(
            host_bridge.clone(),
            host_events.clone(),
            permission_invalidation_pending.clone(),
            settings_invalidation_pending.clone(),
        );
        let permission_picker = cx.new(|cx| {
            PermissionPicker::new(
                PermissionSurface::Settings {
                    configured: None,
                    revision: 0,
                    writable: false,
                },
                locale,
                cx,
            )
        });
        let permission_events = cx.subscribe(&permission_picker, |this, _, mutation, cx| {
            this.select_permission_preset(mutation.clone(), cx);
        });

        let desktop_channel_path = launch::instance_directory().join("desktop/settings.json");
        let desktop_channel_bridge = Rc::new(DesktopChannelFileBridge::new(
            desktop_channel_path.clone(),
            settings_shell::DesktopUpdateChannel::Nightly,
        ));
        let channel_carrier: Rc<dyn DesktopChannelBridge> = desktop_channel_bridge.clone();
        let initial_channel = desktop_channel_bridge.state();
        let mut initial_update = DesktopUpdatePresentation::idle();
        initial_update.configuration_error = initial_channel.error;
        let update_open_bridge = desktop_channel_bridge.clone();
        let update_open_runtime = runtime_handle.clone();
        let update_open_action = Rc::new(move || {
            let bridge = update_open_bridge.clone();
            let path = desktop_channel_path.to_string_lossy().into_owned();
            let handle = update_open_runtime.clone();
            Box::pin(async move {
                // The packaged updater prompt is a separate coordinator seam. The
                // implemented carrier open action must still expose configuration
                // failures, so it reveals the durable settings document it reads.
                if bridge.state().error.is_none() {
                    return false;
                }
                let (tx, rx) = tokio::sync::oneshot::channel();
                handle.spawn(async move {
                    let outcome = open_target_path(&path, OpenTargetOperation::Reveal).await;
                    let _ = tx.send(matches!(outcome, OpenInAppOutcome::Revealed));
                });
                matches!(rx.await, Ok(true))
            }) as futures::future::LocalBoxFuture<'static, bool>
        });
        let desktop_update_bridge = Rc::new(ShellDesktopUpdateBridge::new(
            Some(channel_carrier),
            initial_update,
            update_open_action,
        ));
        let desktop_carrier_slots = Rc::new(RefCell::new(DesktopCarrierSlots::default()));
        let update_subscription = {
            let slots = desktop_carrier_slots.clone();
            desktop_update_bridge.subscribe(Box::new(move |presentation| {
                slots.borrow_mut().update = Some(presentation);
            }))
        };
        let channel_subscription = {
            let slots = desktop_carrier_slots.clone();
            desktop_channel_bridge.subscribe(Box::new(move |state| {
                slots.borrow_mut().channel = Some(state);
            }))
        };
        let settings_sections = settings_composition::SettingsSectionRegistry::new();
        let settings_section_registrations = register_settings_sections(&settings_sections);
        let mut this = Self {
            sidebar_open,
            sidebar_state,
            sidebar_panels,
            sidebar_panel_actions,
            sidebar_more_focus,
            sidebar_dispatch,
            settings_state: SettingsShellState::default(),
            settings_document: SettingsDocumentState::default(),
            settings_desktop_update: DesktopUpdateView::default(),
            settings_desktop_channel: DesktopChannelSource::new(),
            desktop_channel_bridge,
            desktop_update_bridge,
            desktop_channel_menu_open: false,
            desktop_channel_notice_timer: None,
            desktop_update_source: DesktopUpdateSource::new(),
            desktop_carrier_subscriptions: DesktopCarrierSubscriptions {
                channel: Some(channel_subscription),
                update: Some(update_subscription),
            },
            settings_nav_scroll: ScrollHandle::new(),
            settings_options_scroll: ScrollHandle::new(),
            settings_dispatch,
            settings_onboarding_registry,
            onboarding_mount: None,
            onboarding_use_api_key,
            onboarding_api_key_requested: false,
            settings_sections,
            _settings_section_registrations: settings_section_registrations,
            settings_panel_focus: SettingsPanelFocus::new(cx),
            settings_trigger_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            settings_previous_focus: None,
            settings_focus_pending: false,
            host_bridge,
            host_events,
            host_release_tracker: HostReleaseTracker::new(),
            settings_values: BTreeMap::new(),
            settings_served: BTreeSet::new(),
            settings_loading: false,
            settings_describe_rerun: false,
            settings_describe_generation: 0,
            settings_writable: false,
            settings_error: None,
            language_menu_open: false,
            theme_runtime,
            appearance_row,
            font_settings_group,
            theme_snapshot,
            default_text_family,
            default_code_family,
            settings_descriptor_ready: false,
            permission_directory: PermissionDirectory::default(),
            permission_connection_generation: 1,
            permission_picker,
            permission_error: None,
            permission_descriptor_error: None,
            permission_refresh_after_pending: false,
            permission_invalidation_pending,
            settings_invalidation_pending,
            models_store,
            settings_sections,
            settings_account_section: None,
            _settings_section_registrations: settings_section_registrations,
            _browser_settings_report: browser_settings_report,
            models_section,
            browser_settings_report,
            account_ui,
            account_watch: None,
            notification_client,
            notice_stack,
            _notice_store_subscription: notice_store_subscription,
            account_state: None,
            account_profile: None,
            account_balance: None,
            account_stream_failed: false,
            account_generation: 0,
            account_detail_generations: HashMap::new(),
            account_opened_attempt: None,
            account_returned_attempt: None,
            account_requests: HashMap::new(),
            agent_preset_section_controller,
            agent_preset_section,
            agent_preset_seat_controller,
            agent_preset_seat,
            agent_preset_roster_controller,
            agent_preset_stage,
            agent_preset_current_session,
            agent_preset_developer_tools,
            agent_preset_form,
            agent_preset_reconcile_requested: Rc::new(Cell::new(0)),
            agent_preset_reconcile_running: Rc::new(Cell::new(false)),
            _agent_preset_section_observation: agent_preset_section_observation,
            _agent_preset_seat_observation: agent_preset_seat_observation,
            _agent_preset_roster_observation: agent_preset_roster_observation,
            plugin_bundles: None,
            plugin_manager_surface,
            remote_connection_probe_started: false,
            remote_connection_available: false,
            remote_connection: None,
            remote_connection_pairing: Arc::new(std::sync::Mutex::new(None)),
            remote_connection_pairing_task: None,
            remote_connection_clipboard_sender,
            remote_connection_clipboard_receiver,
            _remote_connection_unsubscribers: Vec::new(),
            connection_indicator: Some(ConnectionIndicatorState::Connecting),
            developer_tools: false,
            session_log_upload: false,
            action_cards_enabled: false,
            sidebar_width: layout::SIDEBAR_DEFAULT,
            last_viewport: f32::from(window.viewport_size().width),
            composer,
            composer_stats_open: ComposerStatsOpen::default(),
            composer_stats_mode: PerformanceUsageMode::default(),
            composer_stats_dispatch,
            composer_stats_dispatch,
            context_meter: ContextMeterState::default(),
            context_meter_dispatch,
            composer_stats_dispatch,
            running_clock_active: Cell::new(false),
            workspace_browser,
            session_rename,
            right_sidebar,
            workspace_snapshot,
            workspace_view_store,
            workspace_dirty: false,
            workspace_notice: None,
            workspace_notice_generation: 0,
            workspace_notice_timer: None,
            session_rename_dialog,
            archive_confirm_dialog,
            workspace_toast,
            workspace_toast_seq: 0,
            workspace_search_request: 0,
            workspace_invalidation_key: 0,
            workspace_search_cancel: None,
            directory_picker: LocalDirectoryPicker::new(None),
            workspace_action_busy: false,
            toggle_focus: cx.focus_handle().tab_index(1).tab_stop(true),
            new_session_focus: cx.focus_handle().tab_index(2).tab_stop(true),
            terminal_focus: cx.focus_handle().tab_index(4).tab_stop(true),
            terminal_sidebar: SidebarRightController::new("gpui-local"),
            terminals: None,
            terminal_views: HashMap::new(),
            terminal_presentations: HashMap::new(),
            terminal_layouts: HashMap::new(),
            terminal_watches: HashMap::new(),
            terminal_roster_sender,
            terminal_roster_receiver,
            terminal_agent_controlled: HashMap::new(),
            terminal_shells: Vec::new(),
            terminal_shells_requested: false,
            terminal_selected_shell: None,
            terminal_error: None,
            terminal_scrolls: HashMap::new(),
            terminal_pump_started: false,
            runtime,
            transcript_list: ListState::new(0, ListAlignment::Bottom, px(600.0)),
            transcript_limits: ResidencyLimits::default(),
            compaction_interactions: RefCell::new(BTreeMap::new()),
            compaction_cancellations: RefCell::new(BTreeMap::new()),
            sidebar_scroll: ScrollHandle::new(),
            _central_effects: central_effects,
            central_engine,
            workflow_panels: HashMap::new(),
            session_id: SessionId("local".to_owned()),
            pending_navigations: Rc::new(RefCell::new(Vec::new())),
            files_open: true,
            files_navigator,
            document_preview,
            open_target,
            open_toast,
            open_toast_source,
            manual_workspace,
            file_workspace_key: Some(MANUAL_FILE_WORKSPACE_KEY.to_owned()),
            file_workspace_generation: 0,
            workspace,
            workspace_error,
            workspace_truncated: false,
            workspace_status: None,
            base_entries: Vec::new(),
            files_query: String::new(),
            loaded_dirs: BTreeSet::new(),
            scan_generation: 0,
            scan_in_flight: false,
            scan_pending: false,
            search_generation: 0,
            search_in_flight: false,
            pending_search: None,
            document_generation: 0,
            document_in_flight: false,
            document_poll_in_flight: false,
            pending_document_load: false,
            selected_file: None,
            preview_definitions: builtin_document_previews(),
            active_preview_id: None,
            preview_tab: TextTabState::default(),
            preview_zoom: ZoomPreference::default(),
            operation: None,
            operation_focus: cx.focus_handle().tab_index(5).tab_stop(true),
            open_apps: Vec::new(),
            open_path_cell,
            open_execute: execute.clone(),
            open_report: report.clone(),
            runtime_handle,
            shortcut_system,
            shortcut_reference,
            shortcut_projection: None,
            shortcut_settlements: Vec::new(),
            shortcut_open_requested: false,
            shortcut_recording_acknowledge: false,
            shortcut_recording_active: false,
            shortcut_held: BTreeSet::new(),
            _shortcut_registry_unsubscribe: shortcut_registry_unsubscribe,
            _subscriptions: vec![
                appearance,
                account_events,
                notice_events,
                composer_events,
                workspace_events,
                session_rename_events,
                archive_confirm_events,
                workspace_toast_events,
                rename_events,
                runtime_subscription,
                terminal_shutdown,
                files_events,
                document_events,
                appearance_events,
                font_events,
                shortcut_write_events,
                permission_events,
            ],
        };
        this.request_permission_catalog(cx);
        this.start_desktop_carrier_listener(desktop_carrier_slots, cx);
        let update_status_read = DesktopUpdateBridge::status(this.desktop_update_bridge.as_ref());
        cx.spawn(async move |entity, cx| {
            let presentation = update_status_read.await;
            let _ = entity.update(cx, |this, cx| {
                this.desktop_update_source.finish_status_read(presentation);
                this.settings_desktop_update = this.desktop_update_source.view().clone();
                cx.notify();
            });
        })
        .detach();
        let channel_read = DesktopChannelBridge::get(this.desktop_channel_bridge.as_ref());
        cx.spawn(async move |entity, cx| {
            let state = channel_read.await;
            let _ = entity.update(cx, |this, cx| {
                this.settings_desktop_channel.finish_initial_read(state);
                cx.notify();
            });
        })
        .detach();
        this.refresh_workspace(cx);
        this.load_open_apps(cx);
        this.start_workspace_polling(cx);
        this.start_host_listener(host_rx, cx);
        this.start_running_clock(cx);
        this.start_account_stream(cx);
        this.host_bridge
            .spawn_events_stream(this.host_events.clone());
        this.refresh_account_data(cx);
        this.request_settings_describe(cx);
        this
    }

    fn start_running_clock(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |entity, cx| {
            loop {
                Timer::after(Duration::from_millis(
                    dsh_client_ui_chat::units::u126a::running::LIVE_RUN_CLOCK_INTERVAL_MS,
                ))
                .await;
                let _ = entity.update(cx, |this, cx| {
                    if this.runtime.read(cx).running_turn_start_ms.is_some() {
                        cx.notify();
                    }
                });
    fn start_desktop_carrier_listener(
        &mut self,
        slots: Rc<RefCell<DesktopCarrierSlots>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |entity, cx| {
            loop {
                if entity.update(cx, |_, _| ()).is_err() {
                    break;
                }
                let (channel, update) = {
                    let mut slots = slots.borrow_mut();
                    (slots.channel.take(), slots.update.take())
                };
                if channel.is_some() || update.is_some() {
                    let _ = entity.update(cx, |this, cx| {
                        if let Some(state) = channel {
                            this.settings_desktop_channel
                                .receive_subscription_state(state.clone());
                            this.desktop_update_bridge
                                .publish_channel_configuration(&state);
                        }
                        if let Some(presentation) = update {
                            this.desktop_update_source
                                .receive_presentation(presentation);
                            this.settings_desktop_update =
                                this.desktop_update_source.view().clone();
                        }
                        cx.notify();
                    });
                }
                Timer::after(Duration::from_millis(50)).await;
            }
        })
        .detach();
    }

    fn start_host_listener(&mut self, rx: mpsc::Receiver<HostEvent>, cx: &mut Context<Self>) {
        cx.spawn(async move |entity, cx| {
            loop {
                let mut events = Vec::new();
                while let Ok(event) = rx.try_recv() {
                    events.push(event);
                }
                let _ = entity.update(cx, |this, cx| {
                    this.drain_remote_connection_clipboard(cx);
                    if !events.is_empty() {
                        for event in events {
                            this.apply_host_event(event, cx);
                        }
                        cx.notify();
                    }
                });
                Timer::after(Duration::from_millis(50)).await;
            }
        })
        .detach();
    }

    fn request_settings_describe(&mut self, cx: &mut Context<Self>) {
        if self.settings_loading {
            self.settings_describe_rerun = true;
            return;
        }
        self.settings_loading = true;
        self.settings_describe_rerun = false;
        self.settings_describe_generation = self.settings_describe_generation.saturating_add(1);
        let generation = self.settings_describe_generation;
        let bridge = self.host_bridge.clone();
        cx.spawn(async move |entity, cx| {
            let result = bridge
                .rpc_local("settings/describe", Vec::new())
                .await
                .map_err(|error| HarnessShell::bounded_text(&error.message, 4 * 1024));
            let _ = entity.update(cx, |this, cx| {
                if generation == this.settings_describe_generation {
                    this.finish_settings_describe(result, cx);
                } else {
                    this.settings_loading = false;
                }
                if this.settings_describe_rerun {
                    this.request_settings_describe(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn finish_settings_describe(&mut self, result: Result<Value, String>, cx: &mut Context<Self>) {
        self.settings_loading = false;
        match result {
            Ok(value) => {
                self.connection_indicator = None;
                if Self::wire_json_allowed(&value) {
                    self.apply_settings_describe(&value, cx);
                } else {
                    let error = "settings/describe exceeded the shell memory budget".to_owned();
                    self.settings_error = Some(error.clone());
                    if !self.settings_descriptor_ready {
                        self.permission_descriptor_error = Some(error);
                    }
                }
            }
            Err(error) => {
                self.connection_indicator = Some(ConnectionIndicatorState::Disconnected);
                self.settings_error = Some(error.clone());
                if !self.settings_descriptor_ready {
                    self.permission_descriptor_error = Some(error.clone());
                }
                self.settings_document.apply_describe(None, Some(error));
            }
        }
    }

    fn accept_settings_namespace(&mut self, value: Value, cx: &mut Context<Self>) {
        self.settings_describe_generation = self.settings_describe_generation.saturating_add(1);
        if self.settings_loading {
            self.settings_describe_rerun = true;
        }
        if !self.settings_descriptor_ready {
            return;
        }
        let Some(ns) = value.get("ns").and_then(Value::as_str).map(str::to_owned) else {
            return;
        };
        let Some((new_nodes, new_text)) = Self::wire_json_measure(&value) else {
            return;
        };
        if !self.settings_values.contains_key(&ns) && self.settings_values.len() >= 128 {
            return;
        }
        let mut retained_nodes = 0usize;
        let mut retained_text = 0usize;
        for (retained_ns, retained) in &self.settings_values {
            if retained_ns == &ns {
                continue;
            }
            let Some((nodes, text)) = Self::wire_json_measure(retained) else {
                return;
            };
            retained_nodes = retained_nodes.saturating_add(nodes);
            retained_text = retained_text.saturating_add(text);
        }
        if retained_nodes.saturating_add(new_nodes) > 20_000
            || retained_text.saturating_add(new_text) > 2 * 1024 * 1024
        {
            return;
        }
        self.settings_values.insert(ns, value);
        self.project_permission_picker(cx);
    }

    fn spawn_permission_read(&mut self, read: permission_domain::Read, cx: &mut Context<Self>) {
        let bridge = self.host_bridge.clone();
        cx.spawn(async move |entity, cx| {
            let result = bridge
                .rpc_local("permissionPresets/catalog", Vec::new())
                .await
                .map_err(|error| {
                    HarnessShell::bounded_text(
                        &format!("{}: {}", error.code, error.message),
                        4 * 1024,
                    )
                })
                .and_then(parse_permission_catalog);
            let _ = entity.update(cx, |this, cx| {
                if this.permission_directory.settle(read, result) {
                    if this.permission_directory.value().is_some() {
                        this.permission_error = None;
    fn apply_host_event(&mut self, event: HostEvent, cx: &mut Context<Self>) {
        match event.method {
            "settings/describe" => {
                self.settings_loading = false;
                match event.result {
                    Ok(value) => {
                        self.connection_indicator = None;
                        // A reachable Host answers describe; its release is
                        // re-probed here because this response is the shell's
                        // connect/reconnect signal, and a Host that changed
                        // releases did so across a reconnect.
                        self.host_bridge.spawn_boot_probe(self.host_events.clone());
                        if Self::wire_json_allowed(&value) {
                            self.apply_settings_describe(&value, cx);
                        } else {
                            self.settings_error =
                                Some("settings/describe exceeded the shell memory budget".into());
                        }
                    }
                    this.project_permission_picker(cx);
                    if this.permission_refresh_after_pending {
                        this.permission_refresh_after_pending = false;
                        this.refresh_permission_catalog(cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn request_permission_catalog(&mut self, cx: &mut Context<Self>) {
        self.permission_refresh_after_pending = false;
        if let Some(read) = self
            .permission_directory
            .connect(Some(self.permission_connection_generation))
        {
            self.spawn_permission_read(read, cx);
        }
    }

    fn refresh_permission_catalog(&mut self, cx: &mut Context<Self>) {
        if self.permission_directory.pending() {
            self.permission_refresh_after_pending = true;
            return;
        }
        if let Some(read) = self.permission_directory.changed() {
            self.spawn_permission_read(read, cx);
        }
    }

    fn project_permission_picker(&mut self, cx: &mut Context<Self>) {
        let configured = self
            .setting("permission", "defaultPreset")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let revision = self
            .settings_values
            .get("permission")
            .and_then(|namespace| namespace.get("revision"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let catalog = self.permission_directory.value().cloned().or_else(|| {
            self.permission_directory
                .failure()
                .map(|_| permission_domain::Catalog {
                    session_options: Vec::new(),
                    default_options: Vec::new(),
                    default_preset: String::new(),
                })
        });
        let locale = cx.global::<Catalog>().locale();
        let writable = self.settings_writable;
        self.permission_picker.update(cx, |picker, cx| {
            picker.project(
                catalog,
                PermissionSurface::Settings {
                    configured,
                    revision,
                    writable,
                },
                locale,
                cx,
            );
        });
    }

    fn select_permission_preset(&mut self, mutation: PermissionMutation, cx: &mut Context<Self>) {
        if !self.settings_writable {
            self.permission_picker.update(cx, |picker, cx| {
                picker.settle(&mutation, cx);
            });
            return;
        }
        self.permission_error = None;
        let args = permission_mutation_args(&mutation);
        let bridge = self.host_bridge.clone();
        cx.spawn(async move |entity, cx| {
            let result = bridge.rpc_local("settings/mutate", args).await;
            let _ = entity.update(cx, |this, cx| {
                this.permission_picker.update(cx, |picker, cx| {
                    picker.settle(&mutation, cx);
                });
                match result {
                    Ok(value)
                        if value.get("ns").and_then(Value::as_str) == Some("permission")
                            && Self::wire_json_allowed(&value) =>
                    {
                        this.permission_error = None;
                        this.settings_error = None;
                        this.accept_settings_namespace(value, cx);
                    }
                    Ok(value) => {
                        this.permission_error = Some(if Self::wire_json_allowed(&value) {
                            "settings/mutate returned the wrong settings namespace".into()
                        } else {
                            "settings/mutate exceeded the shell memory budget".into()
                        });
                    }
                    Err(error) => {
                        this.permission_error =
                            Some(HarnessShell::bounded_text(&error.message, 4 * 1024));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn wire_json_within_budget(value: &Value, nodes: &mut usize, text: &mut usize) -> bool {
        const NODE_BUDGET: usize = 20_000;
        const TEXT_BUDGET: usize = 2 * 1024 * 1024;
        *nodes = nodes.saturating_add(1);
        if *nodes > NODE_BUDGET {
            return false;
        }
        match value {
            Value::String(value) => {
                *text = text.saturating_add(value.len());
                *text <= TEXT_BUDGET
            }
            Value::Array(values) => values
                .iter()
                .all(|value| Self::wire_json_within_budget(value, nodes, text)),
            Value::Object(object) => object.iter().all(|(key, value)| {
                *text = text.saturating_add(key.len());
                *text <= TEXT_BUDGET && Self::wire_json_within_budget(value, nodes, text)
            }),
            _ => true,
        }
    }

    fn wire_json_allowed(value: &Value) -> bool {
        Self::wire_json_within_budget(value, &mut 0, &mut 0)
    }

    fn open_compaction(&mut self, row_seq: u64, summary_seq: u64, cx: &mut Context<Self>) {
        let (client, sessions, session_id) = {
            let runtime = self.runtime.read(cx);
            match (
                runtime.session_client.clone(),
                runtime.sessions.clone(),
                runtime.active_session_id.clone(),
            ) {
                (Some(client), Some(sessions), Some(session_id)) => (client, sessions, session_id),
                _ => return,
            }
        };
        let identity = format!("{}:{row_seq}:{summary_seq}", session_id.as_str());
        let epoch = {
            let mut states = self.compaction_interactions.borrow_mut();
            let state = states
                .entry(row_seq)
                .or_insert_with(|| CompactionInteractionState::new(identity.clone()));
            let retired = state.reset_identity(identity);
            if let Some(retired) = retired {
                self.compaction_cancellations
                    .borrow_mut()
                    .remove(&(row_seq, retired))
                    .map(|cancellation| cancellation.cancel());
            }
            state.begin(true)
        };
        let Some(epoch) = epoch else {
            return;
        };
        let cancellation = CompactionCancellation::default();
        {
            let mut cancellations = self.compaction_cancellations.borrow_mut();
            cancellations.insert((row_seq, epoch), cancellation.clone());
            while cancellations.len() > 128 {
                let Some(oldest) = cancellations.keys().next().copied() else {
                    break;
                };
                if let Some(cancellation) = cancellations.remove(&oldest) {
                    cancellation.cancel();
                }
            }
        }
        let backend = NativeCompactionBackend {
            client,
            sessions,
            events: self.host_events.clone(),
        };
        let events = self.host_events.clone();
        let locale = cx.global::<Catalog>().locale();
        let session_id = session_id.to_string();
        self.host_bridge.runtime.spawn(async move {
            let failure =
                open_compaction_summary(&backend, &session_id, summary_seq, cancellation, locale)
                    .await;
            let _ = events.send(HostEvent {
                method: COMPACTION_SETTLED_EVENT,
                result: Ok(json!({
                    "rowSeq": row_seq,
                    "epoch": epoch,
                    "failure": failure,
                })),
            });
        });
        cx.notify();
    fn wire_json_measure(value: &Value) -> Option<(usize, usize)> {
        let mut nodes = 0usize;
        let mut text = 0usize;
        Self::wire_json_within_budget(value, &mut nodes, &mut text).then_some((nodes, text))
    }

    fn apply_host_event(&mut self, event: HostEvent, cx: &mut Context<Self>) {
        if event.method == "$events" {
            if let Ok(value) = event.result {
                let name = value.get("event").and_then(Value::as_str).unwrap_or("");
                let args = value.get("args").cloned().unwrap_or(Value::Null);
                if name.starts_with("plugin-manager/") {
                    self.plugin_manager_surface.update(cx, |surface, cx| {
                        surface.host_event(name, &args, cx);
                    });
                }
            }
            return;
        }
        match event.method {
            "settings/describe" => self.finish_settings_describe(event.result, cx),
            "settings/mutate" => match event.result {
                Ok(value) => {
                    self.settings_error = None;
                    let previous_performance_mode = self.performance_usage_mode();
                    if let Some(ns) = value.get("ns").and_then(Value::as_str)
                    if let Some(ns) = value.get("ns").and_then(Value::as_str).map(str::to_owned)
                        && Self::wire_json_allowed(&value)
                        && (self.settings_values.contains_key(&ns)
                            || self.settings_values.len() < 128)
                    {
                        self.settings_values.insert(ns.clone(), value);
                        if ns == "locale" {
                            self.adopt_locale_preference(cx);
                        } else if ns == "ui-theme" {
                            let theme_value = self
                                .settings_values
                                .get("ui-theme")
                                .and_then(|namespace| namespace.get("value"))
                                .cloned()
                                .unwrap_or_else(|| json!({}));
                            if let Ok(section) =
                                serde_json::from_value::<ThemeSettings>(theme_value)
                            {
                                self.theme_runtime.adopt(section);
                                let snapshot = self.theme_runtime.snapshot();
                                self.theme_snapshot = snapshot.clone();
                                self.apply_theme_snapshot(&snapshot, cx);
                                self.appearance_row.update(cx, |row, cx| row.sync(cx));
                                self.font_settings_group.update(cx, |row, cx| row.sync(cx));
                            }
                        }
                    }
                    if previous_performance_mode != self.performance_usage_mode() {
                        apply_stats_pill_gesture(
                            &mut self.composer_stats_open,
                            dsh_client_ui_chat::units::u115a::stats_pills::StatsPillGesture::CloseAll,
                        );
                    }
                    self.accept_settings_namespace(value, cx);
                }
                Err(error) => {
                    self.settings_error = Some(error);
                    self.request_settings_describe(cx);
                }
            },
            "permissionPresets/events-ready" => {
                self.permission_connection_generation =
                    self.permission_connection_generation.saturating_add(1);
                self.request_permission_catalog(cx);
                self.request_settings_describe(cx);
            }
            "permission-presets/catalog-changed" => {
                self.permission_invalidation_pending
                    .store(false, Ordering::SeqCst);
                self.refresh_permission_catalog(cx);
            }
            "settings/document-updated" => {
                self.settings_invalidation_pending
                    .store(false, Ordering::SeqCst);
                self.request_settings_describe(cx);
            }
            "settings/openSettingsDocument" => {
                self.settings_document
                    .finish_open(event.result.err().map(Into::into));
            }
            "shell/hostBootProbe" => {
                if let Ok(value) = event.result {
                    let release = if value.is_null() {
                        None
                    } else {
                        value
                            .get("version")
                            .and_then(Value::as_str)
                            .map(|version| WebBootRelease {
                                version: version.to_owned(),
                                commit: value
                                    .get("commit")
                                    .and_then(Value::as_str)
                                    .map(str::to_owned),
                            })
                    };
                    self.host_release_tracker.observe(release);
                }
            }
            "account/getState"
            | "account/startSignIn"
            | "account/cancelSignIn"
            | "account/signOut" => {
                let result = event.result;
                if let Ok(value) = result.clone()
                    && let Ok(state) = remote::sanitize_account_view(&value)
                {
                    self.accept_account_state(state, false, cx);
                }
                if event.method != "account/getState" {
                    self.settle_account_request(event.method, result.map(|_| None), cx);
                }
            }
            "account/getProfile" => {
                if self.account_detail_generations.get(event.method)
                    == Some(&self.account_generation)
                {
                    self.account_profile = match event.result {
                        Ok(value) => Self::parse_account_profile(&value),
                        Err(_) => Some(AccountQuery::Failed),
                    };
                    self.refresh_account_ui(cx);
                }
            }
            "account/getBalance" => {
                if self.account_detail_generations.get(event.method)
                    == Some(&self.account_generation)
                {
                    self.account_balance = match event.result {
                        Ok(value) => Self::parse_account_balance(&value),
                        Err(_) => Some(AccountQuery::Failed),
                    };
                    self.refresh_account_ui(cx);
                }
            }
            "account/notifications-updated" => {
                self.sync_notice_stack(cx);
            }
            "account/hasRunningAccountTasks" => {
                let running = event
                    .result
                    .as_ref()
                    .ok()
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.settle_account_request(
                    event.method,
                    event.result.map(|_| {
                        Some(if running {
                            SignOutImpact::Running
                        } else {
                            SignOutImpact::Idle
                        })
                    }),
                    cx,
                );
            }
            "pluginManager/listBundles" => {
                if let Ok(value) = event.result {
                    self.plugin_bundles = Some(value);
                }
            }
            "shortcuts/config" => {
                if let Ok(value) = event.result
                    && let Ok(snapshot) = serde_json::from_value(value)
                {
                    self.shortcut_system.registry.configure(snapshot);
                }
            }
            "settings/open-shortcut" => {
                self.settings_state.open();
                self.request_settings_describe();
            }
            "settings/close-shortcut" => {
                self.settings_state.close();
            }
            "shortcuts/open" | "shortcuts/changed" => {}
            _ if event.method == COMPACTION_OPEN_EVENT => {
                if let Ok(value) = event.result
                    && let (Some(key), Some(markdown)) = (
                        value.get("key").and_then(Value::as_str),
                        value.get("markdown").and_then(Value::as_str),
                    )
                {
                    let key = key.to_owned();
                    let markdown = markdown.to_owned();
                    self.right_sidebar.update(cx, |view, cx| {
                        loop {
                            let compaction_tabs: Vec<(String, Option<String>)> = view
                                .controller
                                .layout
                                .primary
                                .tabs
                                .iter()
                                .filter(|tab| tab.id == "compaction-summary")
                                .map(|tab| (occurrence_key(tab), tab.content_key.clone()))
                                .collect();
                            if compaction_tabs.len() < MAX_COMPACTION_PREVIEW_TABS {
                                break;
                            }
                            let Some((oldest, _)) = compaction_tabs
                                .iter()
                                .find(|(_, content_key)| {
                                    content_key.as_deref() != Some(key.as_str())
                                })
                                .cloned()
                            else {
                                break;
                            };
                            close_tab(&mut view.controller.layout.primary, &oldest);
                        }
                        view.controller.open_content(
                            "compaction-summary",
                            Some(markdown),
                            Some(key),
                            Some(dsh_client_ui_chat::units::u115a::locale::t(
                                cx.global::<Catalog>().locale(),
                                "message.compaction",
                            )),
                        );
                        cx.notify();
                    });
                }
            }
            _ if event.method == COMPACTION_SETTLED_EVENT => {
                if let Ok(value) = event.result
                    && let (Some(row_seq), Some(epoch)) = (
                        value.get("rowSeq").and_then(Value::as_u64),
                        value.get("epoch").and_then(Value::as_u64),
                    )
                {
                    let failure = value
                        .get("failure")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    if let Some(state) = self.compaction_interactions.borrow_mut().get_mut(&row_seq)
                    {
                        state.finish(epoch, failure);
                    }
                    self.compaction_cancellations
                        .borrow_mut()
                        .remove(&(row_seq, epoch));
            "agentPresets/list" => {
                if let Ok(value) = event.result {
                    self.agent_presets = Some(value);
                }
            }
            "shortcuts/config" => {
                if let Ok(value) = event.result
                    && let Ok(snapshot) = serde_json::from_value(value)
                {
                    self.shortcut_system.registry.configure(snapshot);
                }
            }
            "shortcuts/open" => {
                self.shortcut_open_requested = true;
            }
            "settings/open-shortcut" => {
                self.settings_state.open();
                self.request_settings_describe();
            }
            "settings/close-shortcut" => {
                self.settings_state.close();
            }
            "shortcuts/recording" => {
                if let Ok(value) = event.result
                    && let Some(active) = value.as_bool()
                {
                    cx.clear_key_bindings();
                    cx.bind_keys(shell_key_bindings(!active));
                    self.shortcut_recording_active = active;
                    self.shortcut_held.clear();
                    self.shortcut_recording_acknowledge |= active;
                }
            }
            "shortcuts/changed" => {}
            _ => {}
        }
    }

    fn apply_settings_describe(&mut self, value: &Value, cx: &mut Context<Self>) {
        let previous_performance_mode = self.performance_usage_mode();
        self.settings_error = None;
        self.permission_descriptor_error = None;
        self.settings_descriptor_ready = true;
        self.settings_writable = value
            .get("writable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.settings_document
            .apply_describe(value.get("hasDocument").and_then(Value::as_bool), None);
        let mut namespaces_retained = BTreeMap::new();
        if let Some(namespaces) = value.get("namespaces").and_then(Value::as_array) {
            for namespace in namespaces.iter().take(128) {
            // The describe directory is the complete served-namespace list, so
            // the served set is replaced rather than accumulated: a namespace
            // that drops out of the directory ends its `whileServed` lifetime,
            // exactly as the oracle config-forms mirror disposes its rows.
            let mut served = BTreeSet::new();
            for namespace in namespaces {
                if let Some(ns) = namespace.get("ns").and_then(Value::as_str) {
                    namespaces_retained.insert(ns.to_owned(), namespace.clone());
                    served.insert(ns.to_owned());
                    self.settings_values
                        .insert(ns.to_owned(), namespace.clone());
                }
            }
            self.settings_served = served;
        }
        self.settings_values = namespaces_retained;
        self.project_permission_picker(cx);
        if let Some(preference) = self.setting("locale", "preference").and_then(Value::as_str) {
            if let Some(locale) = Locale::ALL
                .iter()
                .copied()
                .find(|locale| locale.code() == preference)
            {
                cx.update_global::<Catalog, _>(|catalog, _| catalog.set_locale(locale));
                let lifecycle = self.notification_client.lifecycle.clone();
                cx.spawn(async move |_, _| locale_changed(&lifecycle, locale.code()).await)
                    .detach();
            }
        }
        if let Some(preference) = self
            .setting("ui-theme", "preference")
            .and_then(Value::as_str)
        {
            let preference = match preference {
                "light" => Some(dsh_ui_prelude::ThemePreference::Light),
                "dark" => Some(dsh_ui_prelude::ThemePreference::Dark),
                "system" => Some(dsh_ui_prelude::ThemePreference::System),
                _ => None,
            };
            if let Some(preference) = preference {
                cx.update_global::<Theme, _>(|theme, _| theme.set_preference(preference));
            }
        self.adopt_locale_preference(cx);

        let theme_value = self
            .settings_values
            .get("ui-theme")
            .and_then(|namespace| namespace.get("value"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        if let Ok(section) = serde_json::from_value::<ThemeSettings>(theme_value) {
            self.theme_runtime.adopt(section);
            let snapshot = self.theme_runtime.snapshot();
            self.theme_snapshot = snapshot.clone();
            self.apply_theme_snapshot(&snapshot, cx);
        }
        let writable = self.settings_writable;
        self.appearance_row.update(cx, |row, cx| {
            row.set_writable(writable, cx);
            row.sync(cx);
        });
        self.font_settings_group.update(cx, |row, cx| {
            row.set_writable(writable, cx);
            row.sync(cx);
        });
        if let Some(enabled) = self
            .setting("ui-settings", "enabled")
            .and_then(Value::as_bool)
        {
            self.developer_tools = enabled;
            self.agent_preset_developer_tools.set(enabled);
            if !enabled {
                *self.agent_preset_stage.borrow_mut() = AgentPresetStage::default();
                let seat = self.agent_preset_seat_controller.clone();
                cx.spawn(async move |_| {
                    seat.apply().await;
                })
                .detach();
            }
            self.reconcile_agent_preset_coding_tools(cx);
        }
        if let Some(enabled) = self
            .setting("session-log-deepseek", "enabled")
            .and_then(Value::as_bool)
        {
            self.session_log_upload = enabled;
        }
        if let Some(enabled) = self
            .setting("action-cards", "enabled")
            .and_then(Value::as_bool)
        {
            self.action_cards_enabled = enabled;
        }
        let revision = self
            .settings_values
            .get("agent-preset-registry")
            .and_then(|namespace| namespace.get("revision"))
            .and_then(Value::as_u64);
        self.agent_preset_form.set(PresetFormSnapshot {
            status: ConfigFormStatus::Ready,
            writable: self.settings_writable,
            revision,
        });
        self.reload_agent_preset_surfaces(cx);
        if previous_performance_mode != self.performance_usage_mode() {
            apply_stats_pill_gesture(
                &mut self.composer_stats_open,
                dsh_client_ui_chat::units::u115a::stats_pills::StatsPillGesture::CloseAll,
            );
        }
    }

    fn setting(&self, ns: &str, key: &str) -> Option<&Value> {
        self.settings_values.get(ns)?.get("value")?.get(key)
    }

    fn close_stats_popover_on_escape(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape"
            && self.composer_stats_open != ComposerStatsOpen::default()
        {
            self.composer_stats_open = ComposerStatsOpen::default();
            cx.notify();
        }
    }

    fn performance_usage_mode(&self) -> PerformanceUsageMode {
        match self
            .setting("ui-chat", "performanceUsage")
            .and_then(Value::as_str)
        {
            Some("compact") => PerformanceUsageMode::Compact,
            _ => PerformanceUsageMode::Detailed,
        }
    }

    fn persist_setting(&mut self, ns: &'static str, key: &'static str, value: Value) {
        self.persist_settings_ops(
            ns,
            vec![json!({ "op": "set", "path": [key], "value": value })],
        );
    }

    fn persist_settings_ops(&mut self, ns: &'static str, ops: Vec<Value>) {
        if ops.is_empty() {
            return;
        }
        let revision = self
            .settings_values
            .get(ns)
            .and_then(|namespace| namespace.get("revision"))
            .and_then(Value::as_u64);
        let mut args = vec![json!(ns), Value::Array(ops)];
        if let Some(revision) = revision {
            args.push(json!(revision));
        }
        self.host_bridge
            .spawn_rpc("settings/mutate", args, self.host_events.clone());
    }

    fn start_account_stream(&mut self, cx: &mut Context<Self>) {
        if self.account_watch.is_some() {
            return;
        }
        let Some(backend) = self.host_bridge.backend.clone() else {
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        self.account_watch = Some(remote::NativeAccountWatch::start(backend, tx));
        cx.spawn(async move |entity, cx| {
            while let Some(event) = rx.recv().await {
                if entity
                    .update(cx, |this, cx| this.apply_account_stream_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_account_stream_event(
        &mut self,
        event: remote::NativeAccountStreamEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            remote::NativeAccountStreamEvent::Update {
                credentials_changed,
                state,
            } => {
                self.accept_account_state(state, credentials_changed, cx);
            }
            remote::NativeAccountStreamEvent::Failed => {
                self.account_stream_failed = true;
                notification_plugin_disposed(&self.notification_client.lifecycle);
                self.refresh_account_ui(cx);
            }
            remote::NativeAccountStreamEvent::Expired => {
                self.account_ui
                    .update(cx, |ui, cx| ui.notify_account(true, cx));
            }
        }
    }

    /// Apply one sanitized Host account frame. Every frame invalidates detail reads,
    /// exactly as the oracle publication does; signed-in frames then start one
    /// coalesced replacement read.
    fn accept_account_state(
        &mut self,
        state: Value,
        credentials_changed: bool,
        cx: &mut Context<Self>,
    ) {
        let previous_status = self
            .account_state
            .as_ref()
            .and_then(|state| state.get("status"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let previous_phase = self
            .account_state
            .as_ref()
            .and_then(|state| state.get("attempt"))
            .and_then(|attempt| attempt.get("phase"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let status = state
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        self.account_state = Some(state);
        self.account_stream_failed = false;
        self.account_generation = self.account_generation.wrapping_add(1);
        self.account_detail_generations.clear();
        self.account_profile = None;
        self.account_balance = None;
        let signed_in = account_notifications::notification_account_signed_in(&status, false);
        account_ui_changed(
            &self.notification_client.lifecycle,
            signed_in,
            credentials_changed || previous_status != status,
        );
        self.refresh_account_ui(cx);
        self.handle_account_state_side_effects(&previous_status, &previous_phase, cx);
        self.refresh_account_details(cx);
    }

    fn handle_account_state_side_effects(
        &mut self,
        _previous_status: &str,
        previous_phase: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &self.account_state else {
            return;
        };
        let attempt = state.get("attempt").filter(|attempt| !attempt.is_null());
        if let Some(attempt) = attempt {
            let id = attempt
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let phase = attempt.get("phase").and_then(Value::as_str);
            if phase == Some("waiting-browser")
                && self.account_opened_attempt.as_deref() != Some(id)
                && let Some(url) = attempt.get("authorizeUrl").and_then(Value::as_str)
            {
                self.account_opened_attempt = Some(id.to_owned());
                if let Ok(url) = authorize_url_with_theme(url, cx.theme().appearance) {
                    cx.open_url(&url);
                }
            }
            if matches!(phase, Some("failed" | "expired"))
                && self.account_returned_attempt.as_deref() != Some(id)
            {
                self.account_returned_attempt = Some(id.to_owned());
                cx.activate(true);
            }
            if state.get("status").and_then(Value::as_str) == Some("credential-stored")
                && phase == Some("succeeded")
                && previous_phase != "succeeded"
            {
                self.host_bridge.spawn_rpc_named(
                    "session/initializeDefaultModel",
                    json!({}),
                    self.host_events.clone(),
                );
            }
        }
    fn configured_family(normalized: &str, fallback: &str) -> String {
        let first = normalized
            .split(',')
            .next()
            .map(str::trim)
            .unwrap_or_default()
            .trim_matches('"')
            .trim_matches('\'');
        if first.is_empty() {
            fallback.to_owned()
        } else {
            first.to_owned()
        }
    }

    fn apply_theme_snapshot(&mut self, snapshot: &ThemeSnapshot, cx: &mut Context<Self>) {
        let text_family = Self::configured_family(
            snapshot.font_families.get(FontRole::Text),
            &self.default_text_family,
        );
        let code_family = Self::configured_family(
            snapshot.font_families.get(FontRole::Code),
            &self.default_code_family,
        );
        cx.update_global::<Theme, _>(|theme, _| {
            theme.set_preference(snapshot.preference);
            theme.typography.text_family = text_family.into();
            theme.typography.code_family = code_family.into();
            theme
                .typography
                .set_content_font_size(snapshot.font_sizes.get(FontRole::Text) as f32);
            theme.typography.code_font_size = snapshot.font_sizes.get(FontRole::Code) as f32;
        });
    }

    fn adopt_locale_preference(&self, cx: &mut Context<Self>) {
        let Some(preference) = self.setting("locale", "preference").and_then(Value::as_str) else {
            return;
        };
        if let Some(locale) = Locale::ALL
            .iter()
            .copied()
            .find(|locale| locale.code() == preference)
        {
            cx.update_global::<Catalog, _>(|catalog, _| catalog.set_locale(locale));
            let code = locale.code();
            self.appearance_row
                .update(cx, |row, cx| row.set_locale(code, cx));
            self.font_settings_group
                .update(cx, |row, cx| row.set_locale(code, cx));
        }
    }

    fn select_locale(&mut self, locale: Locale, cx: &mut Context<Self>) {
        cx.update_global::<Catalog, _>(|catalog, _| catalog.set_locale(locale));
        let code = locale.code();
        self.appearance_row
            .update(cx, |row, cx| row.set_locale(code, cx));
        self.font_settings_group
            .update(cx, |row, cx| row.set_locale(code, cx));
        self.persist_setting("locale", "preference", json!(locale.code()));
        self.language_menu_open = false;
        cx.notify();
    }

    fn persist_theme_delta(&mut self, previous: &ThemeSnapshot, next: &ThemeSnapshot) {
        let mut ops = Vec::new();
        if previous.preference != next.preference {
            ops.push(json!({
                "op": "set",
                "path": ["preference"],
                "value": next.preference.as_str(),
            }));
        }
        for role in FontRole::ALL {
            let size = next.font_sizes.get(role);
            if previous.font_sizes.get(role) != size {
                ops.push(json!({
                    "op": "set",
                    "path": [role.spec().field],
                    "value": size,
                }));
            }
            let family = next.font_families.get(role);
            if previous.font_families.get(role) != family {
                ops.push(json!({
                    "op": "set",
                    "path": [role.family_field()],
                    "value": family,
                }));
            }
        }
        self.persist_settings_ops("ui-theme", ops);
    }

    fn theme_rows_changed(&mut self, cx: &mut Context<Self>) {
        let next = self.theme_runtime.snapshot();
        if next != self.theme_snapshot {
            self.persist_theme_delta(&self.theme_snapshot.clone(), &next);
            self.theme_snapshot = next.clone();
            self.apply_theme_snapshot(&next, cx);
        }
        cx.notify();
    }

    fn account_client_metadata(&self, cx: &App) -> Value {
        let locale = cx.global::<Catalog>().locale().code();
        let offset = chrono::Local::now().offset().local_minus_utc();
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "locale": locale,
            "timezoneOffsetSeconds": offset,
        })
    }

    fn account_signed_in(&self) -> bool {
        self.account_state
            .as_ref()
            .and_then(|state| state.get("status"))
            .and_then(Value::as_str)
            == Some("credential-stored")
    }

    fn refresh_account_data(&mut self, cx: &App) {
        self.host_bridge
            .spawn_rpc_named("account/getState", json!({}), self.host_events.clone());
        self.refresh_account_details(cx);
    }

    fn refresh_account_details(&mut self, cx: &App) {
        if !self.account_signed_in() {
            return;
        }
        let client = self.account_client_metadata(cx);
        let generation = self.account_generation;
        self.account_detail_generations
            .insert("account/getProfile", generation);
        self.account_detail_generations
            .insert("account/getBalance", generation);
        self.host_bridge.spawn_rpc_named(
            "account/getProfile",
            json!({ "client": client }),
            self.host_events.clone(),
        );
        self.host_bridge.spawn_rpc_named(
            "account/getBalance",
            json!({ "client": client }),
            self.host_events.clone(),
        );
    }

    fn refresh_account_ui(&mut self, cx: &mut Context<Self>) {
        let signed_in = self
            .account_state
            .as_ref()
            .and_then(|state| state.get("status"))
            .and_then(Value::as_str)
            == Some("credential-stored");
        if signed_in && self.settings_account_section.is_none() {
            self.settings_account_section =
                Some(register_account_settings_section(&self.settings_sections));
        } else if !signed_in {
            self.settings_account_section = None;
        }
        let snapshot = Self::account_snapshot(
            self.account_state.as_ref(),
            self.account_profile.as_ref(),
            self.account_balance.as_ref(),
        );
        let identity = self.account_state.as_ref().and_then(Self::account_identity);
        let profile = self.account_profile.clone();
        let balance = self.account_balance.clone();
        let stream_failed = self.account_stream_failed;
        self.account_ui.update(cx, |ui, cx| {
            ui.apply_remote_identity(identity, stream_failed, true, cx);
            if let Some(profile) = profile {
                ui.apply_profile(profile, cx);
            }
            if let Some(balance) = balance {
                ui.apply_balance(balance, cx);
            }
        });
    }

    fn sync_notice_stack(&mut self, cx: &mut Context<Self>) {
        let active = self.notification_client.lifecycle.active();
        let notices = self.notification_client.notices.snapshot();
        self.notice_stack.update(cx, |stack, cx| {
            stack.sync_account_notices(active, &notices, cx);
        });
    }

    fn account_identity(state: &Value) -> Option<AccountIdentityUi> {
        let links = state.get("links")?;
        let usage = links.get("usageUrl").and_then(Value::as_str)?.to_owned();
        let top_up = links.get("topUpUrl").and_then(Value::as_str)?.to_owned();
        let account_url = usage.strip_suffix("/usage").unwrap_or(&usage).to_owned();
        let signed_in = state.get("status").and_then(Value::as_str) == Some("credential-stored");
        let attempt = state.get("attempt").and_then(|attempt| {
            if attempt.is_null() {
                return None;
            }
            let phase = match attempt.get("phase").and_then(Value::as_str)? {
                "initializing" => AccountPhaseUi::Initializing,
                "waiting-browser" => AccountPhaseUi::WaitingBrowser,
                "exchanging" => AccountPhaseUi::Exchanging,
                "committing" => AccountPhaseUi::Committing,
                "succeeded" => AccountPhaseUi::Succeeded,
                "cancelled" => AccountPhaseUi::Cancelled,
                "expired" => AccountPhaseUi::Expired,
                _ => AccountPhaseUi::Failed,
            };
            Some(dsh_client_ui_settings_account::units::u152b::Attempt {
                id: SharedString::from(attempt.get("id").and_then(Value::as_str)?.to_owned()),
                authorize_url: attempt
                    .get("authorizeUrl")
                    .and_then(Value::as_str)
                    .map(|value| SharedString::from(value.to_owned())),
                phase,
                no_response: attempt.get("errorCode").and_then(Value::as_str)
                    == Some("no-response"),
            })
        });
        Some(AccountIdentityUi {
            signed_in,
            attempt,
            usage_url: usage.into(),
            top_up_url: top_up.into(),
            account_url: account_url.into(),
        })
    }

    fn account_detail_within_budget(value: &Value, nodes: &mut usize, text: &mut usize) -> bool {
        *nodes = nodes.saturating_add(1);
        if *nodes > 512 {
            return false;
        }
        match value {
            Value::String(value) => {
                *text = text.saturating_add(value.len());
                *text <= 65_536
            }
            Value::Array(values) => values
                .iter()
                .all(|value| Self::account_detail_within_budget(value, nodes, text)),
            Value::Object(object) => object.iter().all(|(key, value)| {
                *text = text.saturating_add(key.len());
                *text <= 65_536 && Self::account_detail_within_budget(value, nodes, text)
            }),
            _ => true,
        }
    }

    fn account_detail_allowed(value: &Value) -> bool {
        Self::account_detail_within_budget(value, &mut 0, &mut 0)
    }

    fn bounded_wire_string(value: Option<&Value>, limit: usize) -> Option<SharedString> {
        value
            .and_then(Value::as_str)
            .filter(|value| value.len() <= limit)
            .map(|value| SharedString::from(value.to_owned()))
    }

    fn parse_account_profile(value: &Value) -> Option<AccountQuery<AccountProfileUi>> {
        if value.is_null() {
            return None;
        }
        if !Self::account_detail_allowed(value) {
            return Some(AccountQuery::Failed);
        }
        Some(
            if value.get("status").and_then(Value::as_str) == Some("ready") {
                let profile = value.get("value").cloned().unwrap_or_else(|| json!({}));
                AccountQuery::Ready(AccountProfileUi {
                    id: Self::bounded_wire_string(profile.get("id"), 256),
                    avatar_url: Self::bounded_wire_string(profile.get("avatarUrl"), 4096),
                    name: Self::bounded_wire_string(profile.get("name"), 512),
                    contact: Self::bounded_wire_string(profile.get("contact"), 512),
                })
            } else {
                AccountQuery::Failed
            },
        )
    }

    fn parse_wallet(value: &Value) -> Option<AccountWalletUi> {
        let balance = value.get("balance").and_then(Value::as_str)?;
        let decimal = balance.len() <= 64
            && balance.bytes().any(|byte| byte.is_ascii_digit())
            && balance.bytes().all(|byte| {
                byte.is_ascii_digit() || matches!(byte, b'+' | b'-' | b'.' | b'e' | b'E')
            });
        if !decimal {
            return None;
        }
        Some(AccountWalletUi {
            balance: balance.to_owned(),
            cny: value.get("currency").and_then(Value::as_str) == Some("CNY"),
        })
    }

    fn parse_wallets(value: Option<&Value>) -> Option<Vec<AccountWalletUi>> {
        let rows = value?.as_array()?;
        if rows.len() > 32 {
            return None;
        }
        rows.iter().map(Self::parse_wallet).collect()
    }

    fn parse_account_balance(value: &Value) -> Option<AccountQuery<AccountBalanceUi>> {
        if value.is_null() {
            return None;
        }
        if !Self::account_detail_allowed(value) {
            return Some(AccountQuery::Failed);
        }
        Some(
            if value.get("status").and_then(Value::as_str) == Some("ready") {
                let Some(purchased) = Self::parse_wallets(value.get("value")) else {
                    return Some(AccountQuery::Failed);
                };
                let Some(granted) = Self::parse_wallets(value.get("bonusWallets")) else {
                    return Some(AccountQuery::Failed);
                };
                AccountQuery::Ready(AccountBalanceUi { purchased, granted })
            } else {
                AccountQuery::Failed
            },
        )
    }

    fn settle_account_request(
        &mut self,
        method: &'static str,
        result: Result<Option<SignOutImpact>, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.account_requests.remove(method) else {
            return;
        };
        let result = result.map_err(|_| ());
        self.account_ui.update(cx, |ui, cx| {
            ui.settle(request, result, cx);
        });
    }

    fn spawn_account_write(&mut self, method: &'static str, request: u64, args: Value) {
        self.account_requests.insert(method, request);
        self.host_bridge
            .spawn_rpc_named(method, args, self.host_events.clone());
    }

    fn handle_account_command(&mut self, command: AccountCommand, cx: &mut Context<Self>) {
        match command {
            AccountCommand::RefreshAccount => {
                self.refresh_account_data(cx);
                let lifecycle = self.notification_client.lifecycle.clone();
                cx.spawn(async move |_, _| {
                    account_ui_refreshed(&lifecycle).await;
                })
                .detach();
            }
            AccountCommand::RefreshDetails => {
                self.refresh_account_details(cx);
            }
            AccountCommand::Start { request } => {
                self.account_requests.insert("account/startSignIn", request);
                let bridge = self.host_bridge.clone();
                let events = self.host_events.clone();
                let client = self.account_client_metadata(cx);
                self.host_bridge.runtime.spawn(async move {
                    let result = async {
                        let backend = bridge
                            .backend
                            .clone()
                            .ok_or_else(|| "desktop backend is unavailable".to_owned())?;
                        let origin = host_origin(&backend).await.map_err(|error| error.message)?;
                        host_rpc_named(
                            &backend,
                            "account/startSignIn",
                            json!({
                                "client": client,
                                "callbackOrigin": origin,
                                "loginSource": "desktop",
                            }),
                        )
                        .await
                    }
                    .await;
                    let _ = events.send(HostEvent {
                        method: "account/startSignIn",
                        result,
                    });
                });
            }
            AccountCommand::Cancel { request, attempt } => {
                self.spawn_account_write(
                    "account/cancelSignIn",
                    request,
                    json!({ "attemptId": attempt.as_str() }),
                );
            }
            AccountCommand::CheckRunning { request } => {
                self.spawn_account_write("account/hasRunningAccountTasks", request, json!({}));
            }
            AccountCommand::SignOut { request } => {
                self.spawn_account_write(
                    "account/signOut",
                    request,
                    json!({ "client": self.account_client_metadata(cx) }),
                );
            }
            AccountCommand::OpenSettings { account } => {
                self.begin_settings_open(cx);
                if account {
                    self.settings_state.select("account".to_owned());
                    self.refresh_account_data(cx);
                }
            }
            AccountCommand::OpenExternal(url) => {
                cx.open_url(&url);
            }
            AccountCommand::OpenAuthorization { url, .. } => {
                match authorize_url_with_theme(&url, cx.theme().appearance) {
                    Ok(url) => cx.open_url(&url),
                    Err(_) => cx.open_url(&url),
                }
            }
            AccountCommand::CopyAuthorization { attempt, url, .. } => {
                let copied_url = authorize_url_with_theme(&url, cx.theme().appearance)
                    .unwrap_or_else(|_| url.to_string());
                cx.write_to_clipboard(ClipboardItem::new_string(copied_url.clone()));
                self.account_ui.update(cx, |ui, cx| {
                    ui.clipboard_result(&attempt, &copied_url, true, cx);
                });
            }
            AccountCommand::UseApiKey { model_onboarding } => {
                if model_onboarding
                    && self
                        .onboarding_mount
                        .as_ref()
                        .is_some_and(|mount| mount.id() == "deepseek-official")
                {
                    self.onboarding_api_key_requested = true;
                } else {
                    self.settings_state.open();
                    self.settings_state.select("models".to_owned());
                }
            }
            AccountCommand::Contact => {
                let uid = match &self.account_profile {
                    Some(AccountQuery::Ready(profile)) => profile.id.as_deref().map(str::to_owned),
                    _ => None,
                };
                let device = format!(
                    "os={}; arch={}",
                    std::env::consts::OS,
                    std::env::consts::ARCH
                );
                if let Ok(url) = contact_url(
                    &ContactConfig::default(),
                    ContactContext {
                        uid: uid.as_deref(),
                        version: Some(env!("CARGO_PKG_VERSION")),
                        device_info: &device,
                        width: 0.,
                        height: 0.,
                        pixel_ratio: 1.,
                    },
                ) {
                    cx.open_url(&url);
                }
            AccountCommand::UseApiKey { .. } => {
                self.begin_settings_open(cx);
                self.settings_state.select("models".to_owned());
            }
            AccountCommand::SetLoginVisible(_) => {}
            AccountCommand::AvatarFailed { .. }
            | AccountCommand::SetModelOnboarding(_)
            | AccountCommand::Onboarding(_)
            | AccountCommand::OnboardingVisible(_)
            | AccountCommand::OnboardingWindowActive(_)
            | AccountCommand::OpenPlatform { .. }
            | AccountCommand::PlatformBounds { .. }
            | AccountCommand::ClosePlatform { .. }
            | AccountCommand::HoldQuota
            | AccountCommand::ReleaseQuota
            | AccountCommand::DismissQuota
            | AccountCommand::Track { .. } => {}
            AccountCommand::CompleteModelOnboarding => {
                if self
                    .onboarding_mount
                    .as_ref()
                    .is_some_and(|mount| mount.id() == "deepseek-official")
                {
                    self.complete_settings_onboarding("deepseek-official", cx);
                }
            }
        }
        cx.notify();
    }

    fn credential_onboarding_automatic(&self) -> bool {
        self.setting("ui-settings-models", "credentialOnboarding")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    fn mount_settings_onboarding(
        &mut self,
        id: &str,
        explicit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<SettingsOnboardingMount> {
        match id {
            "welcome-notice" => {
                let host = Rc::new(NativeWelcomeNoticeHost {
                    bridge: self.host_bridge.clone(),
                    events: self.host_events.clone(),
                });
                let entity = cx.new(|cx| WelcomeNotice::new(host, cx));
                let subscription = cx.subscribe(&entity, |this, _, _: &OnboardingComplete, cx| {
                    this.complete_settings_onboarding("welcome-notice", cx);
                });
                Some(SettingsOnboardingMount::Welcome {
                    entity,
                    _subscription: subscription,
                })
            }
            "deepseek-official" => {
                let host = Rc::new(NativeCredentialOnboardingHost {
                    bridge: self.host_bridge.clone(),
                    store: self.models_store.clone(),
                    account: self.account_ui.clone(),
                    use_api_key: self.onboarding_use_api_key.clone(),
                });
                let automatic = !explicit && self.credential_onboarding_automatic();
                let entity = cx
                    .new(|cx| DeepSeekOnboardingDialog::new(host, automatic, explicit, window, cx));
                let subscription = cx.subscribe(&entity, |this, _, _: &OnboardingComplete, cx| {
                    this.complete_settings_onboarding("deepseek-official", cx);
                });
                Some(SettingsOnboardingMount::DeepSeek {
                    entity,
                    _subscription: subscription,
                })
            }
            _ => None,
        }
    }

    fn complete_settings_onboarding(&mut self, id: &str, cx: &mut Context<Self>) {
        self.settings_state.complete_onboarding(id);
        if self
            .onboarding_mount
            .as_ref()
            .map(SettingsOnboardingMount::id)
            == Some(id)
        {
            self.onboarding_mount = None;
        }
        if id == "deepseek-official" {
            *self.onboarding_use_api_key.borrow_mut() = None;
            self.account_ui.update(cx, |ui, cx| {
                ui.set_model_onboarding(false, cx);
            });
        }
        cx.notify();
    }

    fn sync_account_model_onboarding(&mut self, active: bool, cx: &mut Context<Self>) {
        let current = self.account_ui.read(cx).signed_in();
        let _ = current;
        self.account_ui.update(cx, |ui, cx| {
            ui.set_model_onboarding(active, cx);
        });
    }

    fn welcome_onboarding_snapshot(&self) -> (WelcomeStatus, Option<&str>) {
        if self.settings_loading {
            return (WelcomeStatus::Loading, None);
        }
        if self.settings_error.is_some() {
            return (WelcomeStatus::Error, None);
        }
        let acknowledged = self
            .setting("ui-settings-general", "welcomeNoticeVersion")
            .and_then(Value::as_str);
        (WelcomeStatus::Ready, acknowledged)
    }

    fn deepseek_onboarding_snapshot(
        &self,
    ) -> (
        dsh_client_ui_settings_models::units::u155b::ModelsStatus,
        dsh_client_ui_settings_models::units::u155b::OnboardingReadiness,
        Option<OfficialCredentialTarget>,
    ) {
        use dsh_client_ui_settings_models::units::u155b::{
            ModelsStatus as StepStatus, OnboardingReadiness as StepReadiness,
        };
        let state = self.models_store.snapshot();
        let status = match state.status {
            ModelsStatus::Idle => StepStatus::Idle,
            ModelsStatus::Loading => StepStatus::Loading,
            ModelsStatus::Ready => StepStatus::Ready,
            ModelsStatus::Error => StepStatus::Error,
        };
        let readiness = match models_join::onboarding_readiness(&state) {
            models_join::OnboardingReadiness::Loading => StepReadiness::Loading,
            models_join::OnboardingReadiness::AdapterAbsent => StepReadiness::AdapterAbsent,
            models_join::OnboardingReadiness::ProviderReady => StepReadiness::ProviderReady,
            models_join::OnboardingReadiness::CredentialMissing => StepReadiness::CredentialMissing,
            models_join::OnboardingReadiness::Unavailable(reason) => match reason {
                models_join::OnboardingUnavailability::LoadFailed => StepReadiness::LoadFailed,
                models_join::OnboardingUnavailability::ProviderInactive => {
                    StepReadiness::ProviderInactive
                }
                models_join::OnboardingUnavailability::CredentialsUnavailable => {
                    StepReadiness::CredentialsUnavailable
                }
                models_join::OnboardingUnavailability::SettingsReadOnly => {
                    StepReadiness::SettingsReadOnly
                }
                models_join::OnboardingUnavailability::CredentialReadOnly => {
                    StepReadiness::CredentialReadOnly
                }
            },
        };
        let target = state
            .rows
            .iter()
            .find(|row| {
                let route = &row.entry.declaration;
                route.provider == "deepseek-official"
                    && route.settings_ns == "llm-deepseek"
                    && route.settings_path.is_empty()
            })
            .and_then(|row| {
                let namespace = state.namespaces.get("llm-deepseek")?;
                let credential = row.credential.as_ref().or(row.derived_credential.as_ref());
                let reference = row.api_key_env.clone().unwrap_or_else(|| {
                    models_join::derive_key_ref(&row.entry.declaration.provider)
                });
                Some(OfficialCredentialTarget {
                    reference,
                    auth_hints: row
                        .entry
                        .declaration
                        .native_auth
                        .as_ref()
                        .map(|auth| auth.env.clone())
                        .unwrap_or_default(),
                    saved: credential.and_then(|credential| {
                        credential.configured.then(|| {
                            (
                                credential.masked.clone().unwrap_or_default(),
                                credential.writable,
                            )
                        })
                    }),
                    schema_path_resolved: !namespace.schema.is_null(),
                    retry_failure: None,
                })
            });
        (status, readiness, target)
    }

    fn coordinate_settings_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sessions = self.runtime.read(cx).sessions.clone();
        let onboarding_active = sessions.as_ref().is_some_and(|sessions| {
            let list = sessions.list_snapshot();
            let main = list
                .by_id
                .values()
                .find(|summary| summary.retained_by.get("mainView").copied().unwrap_or(0) > 0);
            settings_shell::blank_hero_onboarding_active(
                list.phase == api::SessionListPhase::Ready,
                main.map(|summary| summary.blank),
            )
        });
        let steps = self.settings_onboarding_registry.steps();
        let step = self
            .settings_state
            .coordinate_onboarding(&steps, onboarding_active)
            .map(|step| {
                (
                    step.id.clone(),
                    self.settings_state.requested_onboarding.is_some(),
                )
            });
        if self.onboarding_api_key_requested {
            self.onboarding_api_key_requested = false;
            let callback = self.onboarding_use_api_key.borrow().clone();
            if let Some(callback) = callback {
                callback(window, cx);
            }
        }
        match (
            step,
            self.onboarding_mount
                .as_ref()
                .map(SettingsOnboardingMount::id),
        ) {
            (Some((id, _explicit)), Some(mounted)) if mounted == id => {
                let welcome_entity = match self.onboarding_mount.as_ref() {
                    Some(SettingsOnboardingMount::Welcome { entity, .. }) => Some(entity.clone()),
                    _ => None,
                };
                if let Some(entity) = welcome_entity {
                    let (status, acknowledged) = self.welcome_onboarding_snapshot();
                    entity.update(cx, |notice, cx| {
                        notice.update_snapshot(status, acknowledged, window, cx);
                    });
                }
                let deepseek_entity = match self.onboarding_mount.as_ref() {
                    Some(SettingsOnboardingMount::DeepSeek { entity, .. }) => Some(entity.clone()),
                    _ => None,
                };
                if let Some(entity) = deepseek_entity {
                    let (status, readiness, target) = self.deepseek_onboarding_snapshot();
                    entity.update(cx, |dialog, cx| {
                        dialog.update_snapshot(status, readiness, target, window, cx);
                    });
                }
            }
            (Some((id, explicit)), _) => {
                self.onboarding_mount = self.mount_settings_onboarding(&id, explicit, window, cx);
                if id == "deepseek-official" && self.onboarding_mount.is_some() {
                    self.sync_account_model_onboarding(true, cx);
                }
            }
            (None, _) => {
                if self
                    .onboarding_mount
                    .as_ref()
                    .is_some_and(|mount| mount.id() == "deepseek-official")
                {
                    self.sync_account_model_onboarding(false, cx);
                }
                self.onboarding_mount = None;
                *self.onboarding_use_api_key.borrow_mut() = None;
            }
        }
    }

    fn ensure_models_loaded(&mut self, cx: &mut Context<Self>) {
        if self.models_store.snapshot().status != ModelsStatus::Idle {
            return;
        }
        let load = self.models_store.load();
        cx.spawn(async move |this, cx| {
            load.refresh.await;
            let _ = load.completion.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn request_section_data(&mut self, section: &str, cx: &mut Context<Self>) {
        match section {
            "account" => self.refresh_account_data(cx),
            "models" => self.ensure_models_loaded(cx),
            "agent-presets" if self.agent_presets.is_none() => self.host_bridge.spawn_rpc(
                "agentPresets/list",
                Vec::new(),
                self.host_events.clone(),
            ),
            "plugins" if self.plugin_bundles.is_none() => self.host_bridge.spawn_rpc(
                "pluginManager/listBundles",
            "agent-presets" if self.agent_presets.is_none() => self.host_bridge.spawn_rpc(
                "agentPresets/list",
                Vec::new(),
                self.host_events.clone(),
            ),
            _ => {}
        }
    }

    fn track_product_event(&self, event_name: &'static str, attributes: Value) {
        let Some(backend) = self.host_bridge.backend.clone() else {
            return;
        };
        let event = json!({
            "eventName": event_name,
            "timestamp": chrono::Utc::now().timestamp_millis(),
            "attributes": attributes,
        });
        self.host_bridge.runtime.spawn(async move {
            // Product analytics is deliberately fire-and-forget: transport failure
            // must never interrupt or backfill behind the user action.
            let _ = host_rpc(&backend, "productAnalytics/report", vec![event]).await;
        });
    }

    fn track_sidebar_menu_click(&self, menu_name: &str, position: &'static str) {
        self.track_product_event(
            "sidebar_menu_click",
            json!({ "menu_name": menu_name, "position": position }),
        );
    }

    fn track_more_menu_item_click(&self, action: &'static str) {
        self.track_product_event(
            "more_menu_item_click",
            json!({ "region": "sidebar", "action": action }),
        );
    }

    fn first_sidebar_menu_focus(&self) -> FocusHandle {
        if let Some(panel) = self
            .sidebar_state
            .unpinned_panels(&self.sidebar_panels)
            .first()
            && let Some(handles) = self.sidebar_more_focus.entries.get(&panel.id)
        {
            return handles.row.clone();
        }
        if self
            .sidebar_panels
            .iter()
            .any(|panel| panel.id == sidebar_shell::FIXED_PANEL_ID)
        {
            self.sidebar_more_focus.browse.clone()
        } else {
            self.sidebar_more_focus.create.clone()
        }
    }

    fn handle_sidebar_action(
        &mut self,
        action: SidebarAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            SidebarAction::ToggleSidebar => {
                self.sidebar_open = !self.sidebar_open;
                self.sidebar_state.toggle_collapsed();
            }
            SidebarAction::StartSession(_) => self.reset_session(cx),
            SidebarAction::SelectPanel(id) => {
                if let Some(entry) = official_entry(&id) {
                    self.track_sidebar_menu_click(entry.as_str(), "sidebar");
                }
                self.sidebar_state.select_panel(id.clone());
            }
            SidebarAction::SelectPanelMore(id) => {
                if let Some(entry) = official_entry(&id) {
                    self.track_sidebar_menu_click(entry.as_str(), "sidebar_more");
                }
                if self.sidebar_panels.iter().any(|panel| panel.id == id) {
                    self.sidebar_state.select_panel(id);
                }
            }
            SidebarAction::SetPinned { id, pinned } => {
                self.sidebar_state.pins.set_pinned(&id, pinned);
            }
            SidebarAction::ToggleMoreMenu => {
                self.track_sidebar_menu_click("more", "sidebar");
                self.sidebar_state.more_open = !self.sidebar_state.more_open;
                if self.sidebar_state.more_open {
                    let focus = self.first_sidebar_menu_focus();
                    window.focus(&focus);
                }
            }
            SidebarAction::DismissMoreMenu => {
                self.sidebar_state.more_open = false;
            }
            SidebarAction::BrowsePlugins => {
                self.track_more_menu_item_click("browse_plugins");
                self.sidebar_state
                    .select_panel(sidebar_shell::FIXED_PANEL_ID);
            }
            SidebarAction::CreatePlugin => {
                self.track_more_menu_item_click("create_plugin");
                self.start_creator_draft(cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn agent_preset_view_state(
        state: &dsh_client_ui_agent_preset::units::u154b::AgentPresetSectionState,
    ) -> dsh_client_ui_agent_preset::units::u154a::model::AgentPresetSectionState {
        use dsh_client_ui_agent_preset::units::u154a::model as view_model;
        use dsh_client_ui_agent_preset::units::u154b::section_store::SectionStatus;
        view_model::AgentPresetSectionState {
            status: match state.status {
                SectionStatus::Idle => view_model::RosterStatus::Idle,
                SectionStatus::Loading => view_model::RosterStatus::Loading,
                SectionStatus::Ready => view_model::RosterStatus::Ready,
                SectionStatus::Error => view_model::RosterStatus::Error,
            },
            error: state.error.clone(),
            saving: state.saving,
            rows: state
                .rows
                .iter()
                .map(|row| view_model::AgentPresetRow {
                    id: row.id.clone(),
                    is_default: row.is_default,
                    name: row.name.clone(),
                    description: row.description.clone(),
                    broken: row.broken.clone(),
                })
                .collect(),
            view: state.view.as_ref().map(|view| view_model::PresetView {
                id: view.id.clone(),
                title: view.title.clone(),
                content: view.content.clone(),
            }),
        }
    }

    fn agent_preset_roster_view_state(
        state: &dsh_client_ui_agent_preset::units::u154b::AgentPresetSettingsState,
    ) -> dsh_client_ui_agent_preset::units::u154a::model::AgentPresetSettingsState {
        use dsh_client_ui_agent_preset::units::u154a::model as view_model;
        use dsh_client_ui_agent_preset::units::u154b::settings_store::RosterStatus;
        view_model::AgentPresetSettingsState {
            status: match state.status {
                RosterStatus::Idle => view_model::RosterStatus::Idle,
                RosterStatus::Loading => view_model::RosterStatus::Loading,
                RosterStatus::Ready => view_model::RosterStatus::Ready,
                RosterStatus::Error => view_model::RosterStatus::Error,
                RosterStatus::Unavailable => view_model::RosterStatus::Unavailable,
            },
            options: state
                .options
                .iter()
                .map(|option| view_model::AgentPresetOption {
                    id: option.id.clone(),
                    name: option.name.clone(),
                    description: option.description.clone(),
                })
                .collect(),
            error: state.error.clone(),
        }
    }

    fn agent_preset_seat_view_state(
        state: &dsh_client_ui_agent_preset::units::u154b::AgentPresetSeatState,
    ) -> dsh_client_ui_agent_preset::units::u154a::model::AgentPresetSeatState {
        use dsh_client_ui_agent_preset::units::u154a::model as view_model;
        use dsh_client_ui_agent_preset::units::u154b::seat_store::SeatError;
        view_model::AgentPresetSeatState {
            options: state
                .options
                .iter()
                .map(|option| view_model::AgentPresetOption {
                    id: option.id.clone(),
                    name: option.name.clone(),
                    description: option.description.clone(),
                })
                .collect(),
            current: state.current.clone(),
            error: state.error.as_ref().map(|error| match error {
                SeatError::Message(message) => view_model::SeatError::Message(message.clone()),
                SeatError::Refusal(refusal) => view_model::SeatError::Refused {
                    preset: view_model::AgentPresetOption {
                        id: refusal.preset.id.clone(),
                        name: refusal.preset.name.clone(),
                        description: refusal.preset.description.clone(),
                    },
                    reason: refusal.reason.clone(),
                },
            }),
            busy: state.busy,
            introduce: state.introduce,
        }
    }

    /// Publish the active session shape consumed by the seat and ask the seat to
    /// settle a staged preset when the shape changes (the session-list subscription
    /// in the oracle). The cell is one small summary, not a transcript/cache copy.
    fn sync_agent_preset_current_session(&self, cx: &mut Context<Self>) -> Option<SeatSession> {
        let next = {
            let runtime = self.runtime.read(cx);
            runtime
                .sessions
                .as_ref()
                .zip(runtime.active_session_id.as_ref())
                .and_then(|(sessions, id)| {
                    let summary = sessions.list_snapshot().by_id.get(id)?.clone();
                    Some(SeatSession {
                        id: dsh_client_ui_agent_preset::units::u154b::SessionId(
                            id.as_str().to_owned(),
                        ),
                        blank: summary.blank,
                        agent_preset: summary
                            .projection_values
                            .as_ref()
                            .and_then(|values| values.get("agentPreset"))
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    })
                })
        };
        if self.agent_preset_current_session.borrow().as_ref() != next.as_ref() {
            *self.agent_preset_current_session.borrow_mut() = next.clone();
            let seat = self.agent_preset_seat_controller.clone();
            cx.spawn(async move |_| {
                seat.apply().await;
            })
            .detach();
        }
        next
    }

    /// Coalesce Coding Tools reconciliation exactly as the oracle's request
    /// counter does: overlapping invalidations settle one in-flight pass, then
    /// rerun once when the latest values changed underneath it.
    fn reconcile_agent_preset_coding_tools(&self, cx: &mut Context<Self>) {
        self.agent_preset_reconcile_requested.set(
            self.agent_preset_reconcile_requested
                .get()
                .saturating_add(1),
        );
        if self.agent_preset_reconcile_running.replace(true) {
            return;
        }
        let section = self.agent_preset_section_controller.clone();
        let developer_tools = self.agent_preset_developer_tools.clone();
        let requested = self.agent_preset_reconcile_requested.clone();
        let running = self.agent_preset_reconcile_running.clone();
        let form = self.agent_preset_form.clone();
        let seat = self.agent_preset_seat_controller.clone();
        let roster = self.agent_preset_roster_controller.clone();
        let should_reset = move || !*developer_tools.snapshot();
        cx.spawn(async move |_| {
            loop {
                let generation = requested.get();
                let revision = form.snapshot().revision;
                section.reconcile_coding_tools(&should_reset).await;
                if form.snapshot().revision != revision {
                    seat.load().await;
                    roster.load().await;
                }
                if requested.get() == generation {
                    break;
                }
            }
            running.set(false);
        })
        .detach();
    }

    /// Re-read the live roster after a reconnect/settings invalidation. Loads are
    /// coalesced inside their controllers; the section is refreshed only after it
    /// has been shown, matching the oracle's idle-surface rule.
    fn reload_agent_preset_surfaces(&self, cx: &mut Context<Self>) {
        let roster = self.agent_preset_roster_controller.clone();
        cx.spawn(async move |_| roster.load().await).detach();
        if self
            .agent_preset_section_controller
            .store()
            .snapshot()
            .status
            != dsh_client_ui_agent_preset::units::u154b::section_store::SectionStatus::Idle
        {
            let section = self.agent_preset_section_controller.clone();
            cx.spawn(async move |_| section.load().await).detach();
        }
        let seat = self.agent_preset_seat_controller.clone();
        cx.spawn(async move |_| seat.load().await).detach();
        self.reconcile_agent_preset_coding_tools(cx);
    }

    fn unmount_agent_preset_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_preset_section.update(cx, |view, cx| {
            view.unmount(window, cx);
        });
    }

    fn handle_settings_gesture(
        &mut self,
        gesture: settings_shell::Gesture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use settings_shell::Gesture as G;
        match gesture {
            G::Open => {
                self.settings_state.open();
                self.ensure_remote_connection_probe(cx);
                self.request_settings_describe();
            }
            G::Close => {
                self.unmount_agent_preset_section(window, cx);
                if self.settings_state.active_id.as_deref() == Some("remote-connection") {
                    self.leave_remote_connection_settings();
                }
                self.desktop_channel_menu_open = false;
                self.settings_state.close()
            }
            G::SelectSection(id) => {
                if id == "plugins" {
                    // The Plugins entry owns no settings page: selecting it
                    // closes Settings and opens the Plugins panel, matching
                    // the oracle's PluginsSettingsLink navigation contract.
                    self.unmount_agent_preset_section(window, cx);
                    self.settings_state.close();
                    self.sidebar_open = true;
                    self.sidebar_state.collapsed = false;
                    self.sidebar_state.select_panel("plugins");
                } else {
                    if self.settings_state.active_id.as_deref() == Some("agent-presets")
                        && id != "agent-presets"
                    {
                        self.unmount_agent_preset_section(window, cx);
                    }
                    self.settings_state.select(id.clone());
                    self.request_section_data(&id, cx);
                }
                if self.settings_state.active_id.as_deref() == Some("remote-connection")
                    && id != "remote-connection"
                {
                    self.leave_remote_connection_settings();
                }
                self.settings_state.select(id.clone());
                if id == "remote-connection" {
                    self.activate_remote_connection_settings(cx);
                }
                self.request_section_data(&id, cx);
            }
            G::OpenSection(id) => {
                self.settings_state.open();
                self.ensure_remote_connection_probe(cx);
                self.request_section_data(&id, cx);
                if id == "remote-connection" {
                    self.activate_remote_connection_settings(cx);
                }
                self.settings_state.select(id);
            }
            G::ToggleDeveloperTools(enabled) => {
                self.developer_tools = enabled;
                self.agent_preset_developer_tools.set(enabled);
                if !enabled {
                    *self.agent_preset_stage.borrow_mut() = AgentPresetStage::default();
                    let seat = self.agent_preset_seat_controller.clone();
                    cx.spawn(async move |_| {
                        seat.apply().await;
                    })
                    .detach();
                }
                self.reconcile_agent_preset_coding_tools(cx);
    fn handle_settings_gesture(
        &mut self,
        gesture: settings_shell::Gesture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use settings_shell::Gesture as G;
        match gesture {
            G::Open => {
                self.settings_state.open();
                self.request_settings_describe(cx);
            }
            G::Close => {
                self.unmount_agent_preset_section(window, cx);
                self.settings_state.close()
            G::SelectDesktopChannel(channel) => {
                self.desktop_channel_menu_open = false;
                if let Some(revision) = self.settings_desktop_channel.begin_select(channel) {
                    let bridge = self.desktop_channel_bridge.clone();
                    cx.spawn(async move |entity, cx| {
                        let result = DesktopChannelBridge::set(bridge.as_ref(), channel).await;
                        let _ = entity.update(cx, |this, cx| {
                            this.settings_desktop_channel
                                .finish_select(revision, Some(result));
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
            G::ToggleDesktopChannelMenu => {
                self.desktop_channel_menu_open = !self.desktop_channel_menu_open;
            }
            G::DismissChannelNotice(sequence) => {
                self.settings_desktop_channel.dismiss_notice(sequence);
            }
            G::OpenDesktopUpdate => {
                if let Some(operation) = self.desktop_update_source.begin_open() {
                    self.settings_desktop_update = self.desktop_update_source.view().clone();
                    let bridge = self.desktop_update_bridge.clone();
                    cx.spawn(async move |entity, cx| {
                        let opened = bridge.open_result().await;
                        let _ = entity.update(cx, |this, cx| {
                            this.desktop_update_source.finish_open(operation, !opened);
                            this.settings_desktop_update =
                                this.desktop_update_source.view().clone();
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
            G::DismissReleasePrompt | G::ReloadPage => {}
            G::Reconnect => {
                self.connection_indicator = Some(ConnectionIndicatorState::Connecting);
                self.request_settings_describe();
            }
            G::SelectSection(id) => {
                if self.settings_state.active_id.as_deref() == Some("agent-presets")
                    && id != "agent-presets"
                {
                    self.unmount_agent_preset_section(window, cx);
                }
                self.settings_state.select(id.clone());
                self.request_section_data(&id, cx);
            }
            G::OpenSection(id) => {
                self.settings_state.open();
                self.request_section_data(&id, cx);
                self.settings_state.select(id);
            }
            G::ToggleDeveloperTools(enabled) => {
                self.developer_tools = enabled;
                self.persist_setting("ui-settings", "enabled", json!(enabled));
            }
            G::OpenSettingsDocument => {
                if self.settings_document.begin_open() {
                    self.host_bridge.spawn_rpc(
                        "settings/openSettingsDocument",
                        Vec::new(),
                        self.host_events.clone(),
                    );
                }
            }
            G::SelectDesktopChannel(_) | G::DismissChannelNotice(_) | G::OpenDesktopUpdate => {}
            G::DismissReleasePrompt => {
                self.host_release_tracker.dismiss();
            }
            G::ReloadPage => {
                self.host_release_tracker.dismiss();
                spawn_relaunch_trampoline();
                cx.dispatch_action(&Quit);
            }
            G::Reconnect => {
                self.connection_indicator = Some(ConnectionIndicatorState::Connecting);
                self.reload_agent_preset_surfaces(cx);
                self.request_settings_describe();
                self.request_settings_describe(cx);
            }
            G::OpenOnboarding(id) => {
                self.unmount_agent_preset_section(window, cx);
                self.settings_state.request_onboarding(id);
            }
            _ => {}
        }
        cx.notify();
    }

    fn shortcut_modal(&self, cx: &App) -> Option<String> {
        if self.account_ui.read(cx).overlay_blocks_shell() {
            return Some("other".to_owned());
        }
        self.settings_state.open.then(|| "settings".to_owned())
    }

    fn shortcut_region(&self, window: &Window, cx: &App) -> ShortcutRegion {
        if self.terminal_focus.contains_focused(window, cx) {
            return ShortcutRegion::Terminal;
        }
        let composer_focus = self.composer.read(cx).focus_handle(cx);
        if composer_focus.contains_focused(window, cx)
            || self.operation_focus.contains_focused(window, cx)
        {
            return ShortcutRegion::Editable;
        }
        ShortcutRegion::Page
    }

    fn shortcut_context(
        &self,
        source: ShortcutSource,
        window: &Window,
        cx: &App,
    ) -> ShortcutContext {
        ShortcutContext {
            source: Some(source),
            region: self.shortcut_region(window, cx),
            modal: self.shortcut_modal(cx),
            target: None,
        }
    }

    fn shortcut_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let identity = gpui_key_identity(&event.keystroke);
        if identity.code.is_empty() || identity.composition || identity.alt_graph {
            return;
        }
        if matches!(
            identity.code.as_str(),
            "ControlLeft"
                | "ControlRight"
                | "AltLeft"
                | "AltRight"
                | "ShiftLeft"
                | "ShiftRight"
                | "MetaLeft"
                | "MetaRight"
        ) {
            return;
        }
        if !event.is_held {
            self.shortcut_held.insert(identity.code.clone());
        }
        let second_code = self
            .shortcut_held
            .iter()
            .find(|code| code.as_str() != identity.code)
            .cloned();
        let modifiers = event.keystroke.modifiers;
        let gesture = gesture_from_native_input(
            identity.code,
            second_code,
            modifiers.control,
            modifiers.alt,
            modifiers.shift,
            modifiers.platform,
            event.is_held,
        );
        let context = self.shortcut_context(ShortcutSource::Keyboard, window, cx);
        let mut consumed = false;
        let dispatch = self
            .shortcut_system
            .registry
            .dispatch(&gesture, &context, || consumed = true);
        if consumed || !matches!(dispatch, ShortcutDispatch::Pass) {
            cx.stop_propagation();
        }
    }

    fn shortcut_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, _: &mut Context<Self>) {
        let identity = gpui_key_identity(&event.keystroke);
        self.shortcut_held.remove(&identity.code);
        if identity.code == "MetaLeft" || identity.code == "MetaRight" {
            self.shortcut_held.clear();
        }
    }

    fn sync_shortcut_catalog_locale(&mut self, cx: &App) {
        let locale = cx.global::<Catalog>().locale();
        let copy_locale = self
            .shortcut_system
            .copy
            .read()
            .expect("shortcut copy catalog poisoned")
            .locale();
        if copy_locale != locale {
            self.shortcut_system
                .copy
                .write()
                .expect("shortcut copy catalog poisoned")
                .set_locale(locale);
            self.shortcut_system.registry.refresh_labels(None);
        }
    }

    fn settings_shortcut(&self) -> SettingsShortcutPresentation {
        self.shortcut_system
            .registry
            .catalog()
            .into_iter()
            .find(|row| row.id.0.as_str() == "settings.open")
            .map(|row| SettingsShortcutPresentation {
                keys: row.keys,
                aria: row.aria,
            })
            .unwrap_or_else(|| settings_open_shortcut(Platform::current()))
    }

    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        let context = self.shortcut_context(ShortcutSource::Menu, window, cx);
        self.shortcut_system
            .registry
            .invoke(&ShortcutCommandId::from("settings.open"), &context);
    fn open_settings(&mut self, _: &OpenSettings, _: &mut Window, cx: &mut Context<Self>) {
        self.settings_state.open();
        self.request_settings_describe(cx);
        cx.notify();
    }

    fn open_shortcut_reference(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shortcut_reference.update(cx, |reference, cx| {
            reference.show(window, cx);
        });
    }

    fn shortcut_write_revision(write: &ShortcutWrite) -> u64 {
        match write {
            ShortcutWrite::Set { revision, .. }
            | ShortcutWrite::Reset { revision, .. }
            | ShortcutWrite::ResetAll { revision } => *revision,
        }
    }

    fn handle_shortcut_write(&mut self, write: ShortcutWrite, cx: &mut Context<Self>) {
        let config = self.shortcut_system.registry.config();
        if config.sequence != Self::shortcut_write_revision(&write) {
            self.shortcut_settlements
                .push((write, shortcut_ui::SaveResult::Stale));
            cx.notify();
            return;
        }
        let edit = shortcuts::edit_for_write(&write);
        let revision = config.revision.clone();
        let persistence = Arc::clone(&self.shortcut_system.persistence);
        let handle = self.runtime_handle.clone();
        cx.spawn(async move |this, cx| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            handle.spawn(async move {
                let result = persistence.edit(edit, &revision).await;
                let _ = tx.send(result);
            });
            if let Ok(result) = rx.await {
                let result = shortcuts::save_result(result);
                let _ = this.update(cx, |this, cx| {
                    this.shortcut_settlements.push((write, result));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn sync_shortcut_reference(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let locale = cx.global::<Catalog>().locale();
        let copy_locale = self
            .shortcut_system
            .copy
            .read()
            .expect("shortcut copy catalog poisoned")
            .locale();
        if copy_locale != locale {
            self.shortcut_system
                .copy
                .write()
                .expect("shortcut copy catalog poisoned")
                .set_locale(locale);
            self.shortcut_system.registry.refresh_labels(None);
        }
        if self.shortcut_recording_acknowledge {
            self.shortcut_recording_acknowledge = false;
            self.shortcut_reference.update(cx, |reference, cx| {
                reference.recording_acknowledged(true, window, cx);
            });
        }
        if self.shortcut_open_requested {
            self.shortcut_open_requested = false;
            self.open_shortcut_reference(window, cx);
        }
        let snapshot = shortcuts::snapshot(&self.shortcut_system.registry);
        let fingerprint = shortcuts::fingerprint(&snapshot, locale);
        if self.shortcut_projection != Some(fingerprint) {
            self.shortcut_projection = Some(fingerprint);
            self.shortcut_reference.update(cx, |reference, cx| {
                reference.project(snapshot, locale, window, cx);
            });
        }
        let settlements = std::mem::take(&mut self.shortcut_settlements);
        for (write, result) in settlements {
            self.shortcut_reference.update(cx, |reference, cx| {
                reference.settle(&write, result, window, cx);
            });
        }
    }

    fn shortcut_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let identity = gpui_key_identity(&event.keystroke);
        if self.shortcut_recording_active
            || identity.code.is_empty()
            || identity.composition
            || identity.alt_graph
        {
            return;
        }
        if matches!(
            identity.code.as_str(),
            "ControlLeft"
                | "ControlRight"
                | "AltLeft"
                | "AltRight"
                | "ShiftLeft"
                | "ShiftRight"
                | "MetaLeft"
                | "MetaRight"
        ) {
            return;
        }
        if !event.is_held {
            self.shortcut_held.insert(identity.code.clone());
        }
        let second_code = self
            .shortcut_held
            .iter()
            .find(|code| code.as_str() != identity.code)
            .cloned();
        let modifiers = event.keystroke.modifiers;
        let gesture = gesture_from_native_input(
            identity.code,
            second_code,
            modifiers.control,
            modifiers.alt,
            modifiers.shift,
            modifiers.platform,
            event.is_held,
        );
        let context = ShortcutContext {
            source: Some(ShortcutSource::Keyboard),
            region: ShortcutRegion::Page,
            modal: self.settings_state.open.then(|| "settings".to_owned()),
            target: None,
        };
        let mut consumed = false;
        let dispatch = self
            .shortcut_system
            .registry
            .dispatch(&gesture, &context, || consumed = true);
        if consumed || !matches!(dispatch, ShortcutDispatch::Pass) {
            cx.stop_propagation();
        }
    }

    fn escape_key_down(
    fn unmount_agent_preset_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_preset_section.update(cx, |view, cx| {
            view.unmount(window, cx);
        });
    }

    fn begin_settings_open(&mut self, cx: &mut Context<Self>) {
        if !self.settings_state.open {
            self.settings_focus_pending = true;
            InputModality::set(cx, InputModality::Pointer);
        }
        self.settings_state.open();
    }

    fn open_settings_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_state.open {
            self.settings_previous_focus = window.focused(cx);
        }
        self.begin_settings_open(cx);
    }

    fn close_settings_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_panel_focus.panel.contains_focused(window, cx) {
            if let Some(previous) = &self.settings_previous_focus {
                previous.focus(window);
            } else {
                window.blur();
            }
        }
        self.settings_previous_focus = None;
        self.settings_focus_pending = false;
        self.settings_state.close();
    }

    fn handle_settings_gesture(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if gpui_key_identity(&event.keystroke).code == "Escape" {
            self.close_drawer_surface(window, cx);
            cx.stop_propagation();
        use settings_shell::Gesture as G;
        match gesture {
            G::Open => {
                self.open_settings_modal(window, cx);
                self.request_settings_describe();
            }
            G::Close => {
                self.unmount_agent_preset_section(window, cx);
                self.close_settings_modal(window, cx)
            }
            G::SelectSection(id) => {
                if self.settings_state.active_id.as_deref() == Some("agent-presets")
                    && id != "agent-presets"
                {
                    self.unmount_agent_preset_section(window, cx);
                }
                self.settings_state.select(id.clone());
                self.request_section_data(&id, cx);
            }
            G::OpenSection(id) => {
                self.open_settings_modal(window, cx);
                self.request_section_data(&id, cx);
                self.settings_state.select(id);
                if id == "plugins" {
                    self.settings_state.close();
                    self.sidebar_open = true;
                    self.sidebar_state.collapsed = false;
                    self.sidebar_state.select_panel("plugins");
                } else {
                    self.settings_state.open();
                    self.request_section_data(&id, cx);
                    self.settings_state.select(id);
                }
            }
            G::ToggleDeveloperTools(enabled) => {
                self.developer_tools = enabled;
                self.persist_setting("ui-settings", "enabled", json!(enabled));
            }
            G::OpenSettingsDocument => {
                if self.settings_document.begin_open() {
                    self.host_bridge.spawn_rpc(
                        "settings/openSettingsDocument",
                        Vec::new(),
                        self.host_events.clone(),
                    );
                }
            }
            G::SelectDesktopChannel(_)
            | G::DismissChannelNotice(_)
            | G::OpenDesktopUpdate
            | G::DismissReleasePrompt
            | G::ReloadPage => {}
            G::Reconnect => {
                self.connection_indicator = Some(ConnectionIndicatorState::Connecting);
                self.request_settings_describe();
            }
            _ => {}
        }
    }

    fn shortcut_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, _: &mut Context<Self>) {
        let identity = gpui_key_identity(&event.keystroke);
        self.shortcut_held.remove(&identity.code);
        if identity.code == "MetaLeft" || identity.code == "MetaRight" {
            self.shortcut_held.clear();
        }
    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_modal(window, cx);
        self.request_settings_describe();
        cx.notify();
    }

    /// Fold durable session events into the central Conversation engine and
    /// synchronize keyed workflow surfaces. Remote session wiring uses this
    /// seam for a contiguous event window.
    pub fn apply_session_events(
        &mut self,
        events: Vec<CentralEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.central_engine.replace_window(events) {
            eprintln!("dsh-gpui: conversation engine rejected window: {error}");
        }
        self.sync_workflow_panels(window, cx);
        cx.notify();
    }

    /// Append one contiguous live tail event to the central engine.
    #[allow(dead_code)]
    pub fn append_session_event(
        &mut self,
        event: CentralEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.central_engine.append(event) {
            Ok(true) => {
                self.sync_workflow_panels(window, cx);
                cx.notify();
            }
            Ok(false) => {}
            Err(error) => {
                eprintln!("dsh-gpui: conversation engine rejected event: {error}");
            }
        }
    }

    fn sync_workflow_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nodes = self.central_engine.view_nodes("chat");
        let mut live = std::collections::HashSet::new();
        for node in &nodes {
            let Some(plan) = dsh_client_central_workflows::WorkflowChatNodePlan::from_node(node)
            else {
                continue;
            };
            live.insert(plan.node_key.clone());
            if let Some(entity) = self.workflow_panels.get(&plan.node_key) {
                let data = plan.data.clone();
                entity.update(cx, |panel, cx| {
                    panel.update_data(data, window, cx);
                });
                continue;
            }
            let parent = self.session_id.clone();
            let navigations = self.pending_navigations.clone();
            let open_session: dsh_client_ui_workflow_run::units::u156c::OpenSession =
                Rc::new(move |address: SubagentAddress| {
                    navigations.borrow_mut().push(address);
                });
            let key = plan.node_key.clone();
            let entity = cx.new(|cx| {
                WorkflowRunPanel::new(key, plan.data.clone(), parent, open_session, window, cx)
            });
            self.workflow_panels.insert(plan.node_key, entity);
        }
        self.workflow_panels.retain(|key, _| live.contains(key));
    }

    /// Drain recorded subagent-navigation intents for the workspace/session
    /// owner once real session navigation is bound.
    #[allow(dead_code)]
    pub fn take_pending_navigations(&self) -> Vec<SubagentAddress> {
        std::mem::take(&mut *self.pending_navigations.borrow_mut())
    }

    fn toggle_files(&mut self, _: &ToggleFiles, _: &mut Window, cx: &mut Context<Self>) {
        self.files_open = !self.files_open;
        cx.notify();
    }

    fn navigator_changed(&mut self, navigator: Entity<FilesNavigatorView>, cx: &mut Context<Self>) {
        let (selected, query, expanded) = {
            let view = navigator.read(cx);
            (
                view.controller.state().selected.clone(),
                view.controller.state().query.clone(),
                view.controller.state().expanded.clone(),
            )
        };
        if expanded != self.loaded_dirs {
            self.loaded_dirs = expanded;
            self.refresh_workspace(cx);
        }
        if query != self.files_query {
            self.files_query = query.clone();
            if query.trim().is_empty() {
                self.search_generation = self.search_generation.wrapping_add(1);
                self.pending_search = None;
                let entries = self.base_entries.clone();
                self.apply_file_entries(entries, false, cx);
            } else {
                self.spawn_workspace_search(query, cx);
            }
        }
        if selected != self.selected_file {
            if let Some(path) = selected {
                self.select_workspace_file(path, cx);
            }
        }
    }

    fn apply_file_entries(
        &mut self,
        entries: Vec<WorkspaceEntry>,
        truncated: bool,
        cx: &mut Context<Self>,
    ) {
        self.workspace_truncated = truncated;
        let searching = !self.files_query.trim().is_empty();
        self.files_navigator.update(cx, move |view, cx| {
            let expand: Vec<String> = if searching {
                entries
                    .iter()
                    .filter(|entry| entry.kind == FileEntryKind::Directory)
                    .map(|entry| entry.path.clone())
                    .collect()
            } else {
                Vec::new()
            };
            view.controller.replace_entries(entries);
            for path in expand {
                view.controller.expand(&path);
            }
            cx.notify();
        });
    }

    fn refresh_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(backend) = self.workspace.clone() else {
            return;
        };
        self.scan_generation = self.scan_generation.wrapping_add(1);
        let generation = self.scan_generation;
        if self.scan_in_flight {
            self.scan_pending = true;
            return;
        }
        self.scan_in_flight = true;
        self.scan_pending = false;
        let expanded: Vec<String> = self.loaded_dirs.iter().cloned().collect();
        cx.spawn(async move |this, cx| {
            let scan = cx
                .background_executor()
                .spawn(async move { backend.scan_visible(&expanded) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.scan_in_flight = false;
                if generation == this.scan_generation {
                    match scan {
                        Ok(scan) => {
                            this.workspace_error = None;
                            this.base_entries = scan.entries.clone();
                            if this.files_query.trim().is_empty() {
                                this.apply_file_entries(scan.entries, scan.truncated, cx);
                            } else {
                                let query = this.files_query.clone();
                                this.spawn_workspace_search(query, cx);
                            }
                        }
                        Err(error) => this.workspace_error = Some(error),
                    }
                }
                let pending = this.scan_pending;
                this.scan_pending = false;
                if pending {
                    this.refresh_workspace(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn poll_selected_document(&mut self, cx: &mut Context<Self>) {
        if self.document_poll_in_flight {
            return;
        }
        let (Some(path), Some(backend)) = (self.selected_file.clone(), self.workspace.clone())
        else {
            return;
        };
        self.document_poll_in_flight = true;
        let known = self.preview_tab.version.clone();
        let workspace_generation = self.file_workspace_generation;
        let poll_path = path.clone();
        let generation = self.document_generation;
        let selected_path = path.clone();
        cx.spawn(async move |this, cx| {
            let version = cx
                .background_executor()
                .spawn(async move { backend.version(&poll_path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.document_poll_in_flight = false;
                if workspace_generation != this.file_workspace_generation
                    || this.selected_file.as_deref() != Some(path.as_str())
                {
                    return;
                }
                if !this.preview_tab.auto_refresh {
                if generation != this.document_generation
                    || this.selected_file.as_deref() != Some(selected_path.as_str())
                    || !this.preview_tab.auto_refresh
                {
                    return;
                }
                match version {
                    Ok(Some(version)) if Some(&version) != known.as_ref() => {
                        this.load_selected_document(cx);
                    }
                    Ok(None) if this.preview_tab.failure.is_none() => {
                        this.preview_tab.failure = Some(RemoteFailure::new(
                            "workspace-file/absent",
                            "file is absent",
                        ));
                        this.preview_tab.loading = false;
                        this.update_document_snapshot(cx);
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }

    /// Poll the real filesystem backend at desktop UI cadence. This preserves
    /// live-refresh behavior on platforms where the local capability does not
    /// expose an invalidation stream through the migrated units yet.
    fn start_workspace_polling(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let alive = this
                    .update(cx, |this, cx| {
                        if this.files_open {
                            this.refresh_workspace(cx);
                        }
                        if this.preview_tab.auto_refresh {
                            this.poll_selected_document(cx);
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn spawn_workspace_search(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(backend) = self.workspace.clone() else {
            return;
        };
        self.search_generation = self.search_generation.wrapping_add(1);
        let generation = self.search_generation;
        if self.search_in_flight {
            self.pending_search = Some(query);
            return;
        }
        self.search_in_flight = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let search_backend = backend.clone();
            let search_query = query.clone();
            let scan = cx
                .background_executor()
                .spawn(async move { search_backend.search_entries(&search_query) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.search_in_flight = false;
                if generation == this.search_generation && this.files_query == query {
                    match scan {
                        Ok(scan) => {
                            this.workspace_error = None;
                            this.apply_file_entries(scan.entries, scan.truncated, cx);
                        }
                        Err(error) => this.workspace_error = Some(error),
                    }
                }
                let pending = this.pending_search.take();
                if let Some(pending) = pending {
                    this.spawn_workspace_search(pending, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_document_data(
        backend: &WorkspaceBackend,
        path: &str,
        implementation: &DocumentPreviewDefinition,
    ) -> Result<TextTabState, RemoteFailure> {
        let mut tab = TextTabState {
            mode: Some(implementation.loading),
            content_renderer_id: Some(implementation.id.clone()),
            loading: true,
            ..TextTabState::default()
        };
        let result =
            match implementation.loading {
                DocumentLoadMode::TextPages => {
                    backend
                        .read_text_page(path)
                        .map(|(text, lines, eof, version)| {
                            tab.version = Some(version);
                            tab.eof = eof;
                            tab.pages.insert(
                                1,
                                TextPage {
                                    text,
                                    lines: lines as u32,
                                },
                            );
                        })
                }
                DocumentLoadMode::BytesComplete => backend
                    .read_bytes(path, BINARY_PREVIEW_BYTES)
                    .map(|(data, version)| {
                        let absolute_path = backend
                            .absolute_child(path)
                            .map(|path| path.display().to_string())
                            .unwrap_or_else(|_| path.to_string());
                        tab.version = Some(version.clone());
                        tab.complete = Some(DocumentFileBytes {
                            absolute_path,
                            version,
                            data,
                        });
                        tab.eof = true;
                    }),
                DocumentLoadMode::Renderer => Ok(()),
            };
        tab.loading = false;
        if let Err(message) = result {
            tab.failure = Some(RemoteFailure::new("workspace-file/read-failed", message));
        }
        Ok(tab)
    }

    fn implementation_for(&self, path: &str) -> DocumentPreviewDefinition {
        let candidates = matching_document_previews(&self.preview_definitions, path);
        if let Some(active) = self.active_preview_id.as_deref() {
            if let Some(found) = candidates.iter().find(|candidate| candidate.id == active) {
                return found.clone();
            }
        }
        if let Some(first) = candidates.first() {
            return first.clone();
        }
        self.preview_definitions
            .iter()
            .find(|definition| definition.id.ends_with("/text"))
            .or_else(|| self.preview_definitions.last())
            .expect("builtin document previews include text")
            .clone()
    }

    fn update_document_snapshot(&mut self, cx: &mut Context<Self>) {
        let snapshot = if let Some(path) = self.selected_file.clone() {
            let mut implementations = matching_document_previews(&self.preview_definitions, &path);
            if implementations.is_empty() {
                implementations.push(self.implementation_for(&path));
            }
            let active = self
                .active_preview_id
                .as_deref()
                .and_then(|active| {
                    implementations
                        .iter()
                        .find(|implementation| implementation.id == active)
                        .cloned()
                })
                .or_else(|| implementations.first().cloned());
            let content = document_content(&self.preview_tab);
            let data = active.as_ref().map_or_else(
                || DocumentData::None,
                |implementation| {
                    derive_document_data(
                        implementation,
                        &path,
                        content.as_ref(),
                        ExcelLimits::default(),
                        None,
                    )
                },
            );
            DocumentPreviewSnapshot {
                tab_id: format!("file:{path}"),
                title: path.rsplit('/').next().unwrap_or(path.as_str()).into(),
                path: path.clone(),
                implementations,
                active_implementation: active,
                tab: Some(self.preview_tab.clone()),
                zoom: self.preview_zoom,
                data,
                active_failure: self.preview_tab.failure.clone(),
                selected_sheet: 0,
            }
        } else {
            DocumentPreviewSnapshot::default()
        };
        self.document_preview.update(cx, |view, cx| {
            view.update_snapshot(snapshot, cx);
        });
    }

    fn load_selected_document(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.selected_file.clone() else {
            self.update_document_snapshot(cx);
            return;
        };
        let Some(backend) = self.workspace.clone() else {
            return;
        };
        let implementation = self.implementation_for(&path);
        self.active_preview_id = Some(implementation.id.clone());
        self.preview_tab = TextTabState {
            mode: Some(implementation.loading),
            content_renderer_id: Some(implementation.id.clone()),
            loading: true,
            ..TextTabState::default()
        };
        self.update_document_snapshot(cx);
        self.document_generation = self.document_generation.wrapping_add(1);
        let generation = self.document_generation;
        if self.document_in_flight {
            self.pending_document_load = true;
            return;
        }
        self.document_in_flight = true;
        cx.spawn(async move |this, cx| {
            let load_path = path.clone();
            let load_implementation = implementation.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    Self::load_document_data(&backend, &load_path, &load_implementation)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.document_in_flight = false;
                if generation == this.document_generation {
                    match result {
                        Ok(tab) => this.preview_tab = tab,
                        Err(failure) => {
                            this.preview_tab.loading = false;
                            this.preview_tab.failure = Some(failure);
                        }
                    }
                    this.update_document_snapshot(cx);
                }
                let pending = this.pending_document_load;
                this.pending_document_load = false;
                if pending {
                    this.load_selected_document(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_workspace_file(&mut self, path: String, cx: &mut Context<Self>) {
        if self.selected_file.as_deref() == Some(path.as_str()) {
            return;
        }
        self.selected_file = Some(path.clone());
        self.preview_zoom = ZoomPreference::default();
        if let Some(workspace) = &self.workspace {
            if let Ok(absolute) = workspace.absolute_child(&path) {
                *self.open_path_cell.borrow_mut() = Some(absolute.display().to_string());
            }
        }
        let selection = path.clone();
        self.files_navigator.update(cx, |view, _cx| {
            view.controller.select(&selection);
        });
        self.update_open_target(cx);
        self.load_selected_document(cx);
        cx.notify();
    }

    fn open_applications(&self, locale: Locale) -> Vec<OpenTargetApplication> {
        self.open_apps
            .iter()
            .filter_map(|id| {
                let key = app_label_key(id)?;
                Some(OpenTargetApplication {
                    id: id.clone(),
                    name: open_in_app_message(locale, key),
                    icon: None,
                })
            })
            .collect()
    }

    fn update_open_target(&mut self, cx: &mut Context<Self>) {
        let locale = cx
            .try_global::<Catalog>()
            .map_or(Locale::En, |catalog| catalog.locale());
        let applications = self.open_applications(locale);
        let default_id = applications.first().map(|app| app.id.clone());
        let spec = OpenTargetSpec {
            kind: if self.selected_file.is_some() {
                OpenTargetKind::File
            } else {
                OpenTargetKind::Directory
            },
            applications,
            default_id,
            failed: false,
            busy: false,
            loading: false,
            prominent: false,
            shortcut_keys: None,
            execute: self.open_execute.clone(),
            report: self.open_report.clone(),
            refresh: None,
        };
        self.open_target.update(cx, |view, cx| {
            view.update_spec(spec, cx);
        });
    }

    fn load_open_apps(&mut self, cx: &mut Context<Self>) {
        let handle = self.runtime_handle.clone();
        cx.spawn(async move |this, cx| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            handle.spawn(async move {
                let _ = tx.send(available_open_apps().await);
            });
            let apps = rx.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.open_apps = apps;
                if this.open_path_cell.borrow().is_none() {
                    if let Some(workspace) = &this.workspace {
                        *this.open_path_cell.borrow_mut() =
                            Some(workspace.root().display().to_string());
                    }
                }
                this.update_open_target(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn spawn_open_selected(&mut self, operation: OpenTargetOperation, cx: &mut Context<Self>) {
        let Some(path) = self.open_path_cell.borrow().clone() else {
            return;
        };
        let handle = self.runtime_handle.clone();
        let source = self.open_toast_source.clone();
        cx.spawn(async move |this, cx| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            handle.spawn(async move {
                let outcome = open_target_path(&path, operation).await;
                let _ = tx.send(outcome);
            });
            let outcome = rx
                .await
                .unwrap_or(OpenInAppOutcome::Failed(OpenInAppPathFailure::OpenError));
            source.report(outcome);
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn document_event(&mut self, event: &DocumentPreviewEvent, cx: &mut Context<Self>) {
        match event {
            DocumentPreviewEvent::Reload => self.load_selected_document(cx),
            DocumentPreviewEvent::ToggleWrap => {
                self.preview_tab.wrap = !self.preview_tab.wrap;
                self.update_document_snapshot(cx);
            }
            DocumentPreviewEvent::ToggleAutoRefresh => {
                self.preview_tab.auto_refresh = !self.preview_tab.auto_refresh;
                self.update_document_snapshot(cx);
            }
            DocumentPreviewEvent::FitWidth => {
                self.preview_zoom = ZoomPreference::FitWidth;
                self.update_document_snapshot(cx);
            }
            DocumentPreviewEvent::ZoomFixed(scale) => {
                self.preview_zoom = ZoomPreference::Fixed { scale: *scale };
                self.update_document_snapshot(cx);
            }
            DocumentPreviewEvent::SelectRenderer(id) => {
                self.active_preview_id = Some(id.clone());
                self.load_selected_document(cx);
            }
            DocumentPreviewEvent::OpenExternally => {
                self.spawn_open_selected(OpenTargetOperation::Default, cx);
            }
            DocumentPreviewEvent::Copy => {
                let text = match document_content(&self.preview_tab) {
                    Some(dsh_client_ui_sidebar_documentpreview::units::u164a::face::DocumentContent::Text { text, .. }) => text,
                    _ => self.selected_file.clone().unwrap_or_default(),
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            DocumentPreviewEvent::ZoomIn | DocumentPreviewEvent::ZoomOut => {}
            DocumentPreviewEvent::SelectSheet(index) => {
                self.document_preview.update(cx, |view, cx| {
                    let mut snapshot = view.snapshot().clone();
                    snapshot.selected_sheet = *index;
                    view.update_snapshot(snapshot, cx);
                });
            }
        }
        cx.notify();
    }

    fn begin_file_operation(
        &mut self,
        kind: FileOperationKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = self.selected_file.clone();
        let (target, draft) = match kind {
            FileOperationKind::NewFile | FileOperationKind::NewFolder => {
                let base = selected
                    .as_deref()
                    .and_then(|path| path.rsplit_once('/').map(|(parent, _)| parent.to_string()))
                    .unwrap_or_default();
                (base, String::new())
            }
            FileOperationKind::Rename | FileOperationKind::Delete => {
                let Some(path) = selected else {
                    self.workspace_status = Some("Select a file first".into());
                    cx.notify();
                    return;
                };
                let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                (path, name)
            }
        };
        self.operation = Some(FileOperationState {
            kind,
            target,
            draft,
        });
        window.focus(&self.operation_focus);
        cx.notify();
    }

    fn commit_file_operation(&mut self, cx: &mut Context<Self>) {
        let Some(operation) = self.operation.take() else {
            return;
        };
        let Some(backend) = self.workspace.clone() else {
            return;
        };
        let draft = operation.draft.trim().to_string();
        let path = match operation.kind {
            FileOperationKind::NewFile | FileOperationKind::NewFolder => {
                if draft.is_empty() {
                    self.workspace_error = Some("Enter a file name".into());
                    cx.notify();
                    return;
                }
                if operation.target.is_empty() {
                    draft.clone()
                } else {
                    format!("{}/{draft}", operation.target)
                }
            }
            FileOperationKind::Rename | FileOperationKind::Delete => operation.target.clone(),
        };
        match backend.perform_operation(operation.kind, &path, &draft) {
            Ok(message) => {
                self.workspace_status = Some(message);
                self.workspace_error = None;
                if operation.kind == FileOperationKind::Delete
                    && self.selected_file.as_deref() == Some(path.as_str())
                {
                    self.selected_file = None;
                    *self.open_path_cell.borrow_mut() = self
                        .workspace
                        .as_ref()
                        .map(|workspace| workspace.root().display().to_string());
                    self.update_document_snapshot(cx);
                }
                self.refresh_workspace(cx);
            }
            Err(error) => {
                self.workspace_error = Some(error);
            }
        }
        cx.notify();
    }

    fn file_operation_key(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation.is_none() {
            return;
        }
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => self.operation = None,
            "enter" => return self.commit_file_operation(cx),
            "backspace" => {
                if let Some(operation) = &mut self.operation {
                    operation.draft.pop();
                }
            }
            "tab" => return,
            _ => {
                if let Some(operation) = &mut self.operation {
                    if let Some(ch) = &event.keystroke.key_char {
                        operation.draft.push_str(ch);
                    }
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn import_external_paths(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        let Some(backend) = self.workspace.clone() else {
            return;
        };
        let destination = self
            .selected_file
            .as_deref()
            .and_then(|path| path.rsplit_once('/').map(|(parent, _)| parent.to_string()))
            .unwrap_or_default();
        let paths = paths.to_vec();
        let workspace_generation = self.file_workspace_generation;
        let generation = self.file_workspace_generation;
        self.workspace_status = Some("Importing dropped files…".into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let imported = cx
                .background_executor()
                .spawn(async move { backend.import_paths(&paths, &destination) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if workspace_generation != this.file_workspace_generation {
                if generation != this.file_workspace_generation {
                    return;
                }
                match imported {
                    Ok(paths) => {
                        this.workspace_status = Some(format!("Imported {} item(s)", paths.len()));
                        this.workspace_error = None;
                        let mentions: Vec<String> = paths
                            .iter()
                            .filter_map(|path| format_mention(path, ReferenceKind::File, true))
                            .collect();
                        if !mentions.is_empty() {
                            this.composer.update(cx, |input, cx| {
                                let mut draft = input.draft().text().to_owned();
                                for mention in mentions {
                                    if !draft.is_empty() && !draft.ends_with([' ', '\n']) {
                                        draft.push(' ');
                                    }
                                    draft.push_str(&mention);
                                }
                                input.set_draft(Draft::new(draft.as_str()), cx);
                            });
                        }
                        this.refresh_workspace(cx);
                    }
                    Err(error) => this.workspace_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_reference(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let Some(relative) = workspace.workspace_relative(path) else {
            self.workspace_error = Some(format!("{path} is outside the workspace"));
            cx.notify();
            return;
        };
        self.files_open = true;
        self.select_workspace_file(relative, cx);
    }

    fn file_mentions(text: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut at = 0;
        while let Some(mention) = next_mention(text, at, ReferenceKind::File) {
            out.push((mention.path.to_string(), mention.label.to_string()));
            at = mention.span.end;
        }
        out
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        self.sidebar_state.collapsed = !self.sidebar_open;
        cx.notify();
    }

    fn close_drawer(&mut self, _: &CloseDrawer, window: &mut Window, cx: &mut Context<Self>) {
        self.close_drawer_surface(window, cx);
    }

    fn close_drawer_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_state.open {
            self.settings_state.close();
            cx.notify();
            return;
        }
        if self.sidebar_state.more_open {
            self.sidebar_state.more_open = false;
            window.focus(&self.sidebar_more_focus.anchor);
            cx.notify();
            return;
        }
        if SidebarPresentation::for_viewport(f32::from(window.viewport_size().width))
            == SidebarPresentation::Drawer
        {
            self.sidebar_open = false;
            self.sidebar_state.collapsed = true;
            cx.notify();
        }
    }

    fn start_workspace_session(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        let (sessions, workspaces, terminals) = {
            let runtime = self.runtime.read(cx);
            (
                runtime.sessions.clone(),
                runtime.workspaces.clone(),
                runtime.terminals.clone(),
            )
        };
        let (Some(sessions), Some(workspaces), Some(terminals)) = (sessions, workspaces, terminals)
        else {
            return;
        };
        self.workspace_view_store
            .set_group_expanded(workspace_id.clone(), true);
        let runtime_entity = self.runtime.clone();
        cx.spawn(async move |_, cx| {
            let result =
                connect_workspace_session(sessions.clone(), workspaces, workspace_id, None).await;
            match result {
                Ok(hint) => {
                    let session_id = hint.session_id.clone();
                    let _ = cx.update(|cx| {
                        install_session_runtime(
                            runtime_entity,
                            sessions,
                            terminals,
                            session_id,
                            Some(hint),
                            cx,
                        )
                    });
                }
                Err(error) => {
                    let _ = runtime_entity.update(cx, |runtime, cx| {
                        runtime.error = Some(error);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn reset_session(&mut self, cx: &mut Context<Self>) {
        self.start_session_with_options(None, None, cx);
    }

    fn start_creator_draft(&mut self, cx: &mut Context<Self>) {
        let prompt = entry_customization::creator_prompt(
            EntryRegion::Sidebar,
            cx.global::<Catalog>().locale(),
        );
        self.start_session_with_options(Some("cordis".to_owned()), Some(prompt.to_owned()), cx);
    }

    /// Shared workspace-session starter. `draft_prompt` models
    /// `startSession(undefined, { prompt, whenDraftExists: 'append' })`: the
    /// current text is retained and the localized Creator instructions are
    /// appended as new paragraphs after the target blank session is installed.
    fn start_session_with_options(
        &mut self,
        agent_preset: Option<String>,
        draft_prompt: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let previous_draft = if draft_prompt.is_some() {
            Some(self.composer.read(cx).draft().text().to_owned())
        } else {
            None
        };
        self.composer_stats_open = ComposerStatsOpen::default();
        self.reset_session_with_preset(agent_preset, true, draft_prompt, previous_draft, cx);
    }

    /// Enter the self-referential authoring flow. When navigation will reuse
    /// the visible blank, stage `cordis` so the chip announces it; when that
    /// blank already carries another preset, session creation owns the new
    /// composition and the stage stays untouched, as in the oracle.
    fn start_creator_session(&mut self, cx: &mut Context<Self>) {
        let main_blank = self
            .sync_agent_preset_current_session(cx)
            .filter(|session| session.blank);
        let stage_for_reused_blank = main_blank.as_ref().is_none_or(|session| {
            session
                .agent_preset
                .as_deref()
                .is_none_or(|preset| preset == "cordis")
        });
        if stage_for_reused_blank {
            self.agent_preset_seat_controller.stage("cordis", true);
        }
        self.reset_session_with_preset(Some("cordis".to_owned()), false, None, None, cx);
    }

    fn reset_session_with_preset(
        &mut self,
        agent_preset: Option<String>,
        clear_previous_draft: bool,
        draft_prompt: Option<String>,
        previous_draft: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if clear_previous_draft {
            self.composer.update(cx, |input, cx| {
                input.set_draft(Draft::new(""), cx);
                input.set_placeholder(cx.t(ns::CONVERSATION, "placeholder.hero"), cx);
            });
        }
        let (sessions, workspaces, active_session, terminals) = {
            let runtime = self.runtime.read(cx);
            (
                runtime.sessions.clone(),
                runtime.workspaces.clone(),
                runtime.active_session_id.clone(),
                runtime.terminals.clone(),
            )
        };
        let (Some(sessions), Some(workspaces), Some(terminals)) = (sessions, workspaces, terminals)
        else {
            return;
        };
        let runtime_entity = self.runtime.clone();
        let composer_entity = self.composer.clone();
        cx.spawn(async move |_, cx| {
            let target = {
                let workspace_snapshot = workspaces.snapshot();
                let session_list = sessions.list_snapshot();
                active_session
                    .as_ref()
                    .and_then(|session| {
                        workspace_location_for_session(&workspace_snapshot, &session_list, session)
                    })
                    .map(|(workspace_id, _)| workspace_id)
                    .or_else(|| recent_workspace_id(&workspace_snapshot.items, &session_list))
            };
            let mut target = target;
            if target.is_none() {
                let workspace_snapshot = workspaces.snapshot();
                let session_list = sessions.list_snapshot();
                if workspace_snapshot.items.is_empty() && session_list.ids.is_empty() {
                    if let workspace_api::RemoteResult::Ok(Some(value)) =
                        workspaces.initialize_default(None).await
                    {
                        target = Some(value.workspace.workspace_id);
                    }
                }
            }
            let Some(target) = target else {
                let _ = runtime_entity.update(cx, |runtime, cx| {
                    runtime.error = Some("no workspace is available for a new session".into());
                    cx.notify();
                });
                return;
            };
            let result =
                connect_workspace_session(sessions.clone(), workspaces, target, agent_preset).await;
            match result {
                Ok(hint) => {
                    let session_id = hint.session_id.clone();
                    let _ = cx.update(|cx| {
                        install_session_runtime(
                            runtime_entity,
                            sessions,
                            terminals,
                            session_id,
                            Some(hint),
                            cx,
                        )
                    });
                    if let Some(prompt) = draft_prompt {
                        let mut draft = previous_draft.unwrap_or_default();
                        if !draft.is_empty() {
                            draft.push('\n');
                        }
                        draft.push_str(&prompt);
                        let _ = composer_entity.update(cx, |input, cx| {
                            input.set_draft(Draft::new(draft), cx);
                        });
                    }
                }
                Err(error) => {
                    let _ = runtime_entity.update(cx, |runtime, cx| {
                        runtime.error = Some(error);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn add_workspace(&mut self, cx: &mut Context<Self>) {
        if self.workspace_action_busy {
            return;
        }
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        self.workspace_action_busy = true;
        let picker = self.directory_picker.clone();
        cx.spawn(async move |this, cx| {
            let picked = picker.pick(cx.clone()).await;
            let outcome = match picked {
                Ok(Some(path)) => {
                    match workspaces
                        .create(workspace_api::WorkspaceCreateRequest { path })
                        .await
                    {
                        workspace_api::RemoteResult::Ok(value) => Ok(value.workspace.workspace_id),
                        workspace_api::RemoteResult::Err(error) => {
                            Err(format!("{}: {}", error.code, error.message))
                        }
                    }
                }
                Ok(None) => Ok(String::new()),
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |this, cx| {
                this.workspace_action_busy = false;
                match outcome {
                    Ok(workspace_id) if !workspace_id.is_empty() => {
                        this.start_workspace_session(workspace_id, cx);
                    }
                    Ok(_) => {}
                    Err(error) => {
                        this.show_workspace_notice(error, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_workspace_sessions(&mut self, cx: &mut Context<Self>) {
        let (active_session_id, sessions, workspaces_model) = {
            let runtime = self.runtime.read(cx);
            (
                runtime.active_session_id.clone(),
                runtime.sessions.clone(),
                runtime.workspaces.clone(),
            )
        };
        let Some(sessions) = sessions else {
            return;
        let active_session_id = self.runtime.read(cx).active_session_id.clone();
        let active_workspace_hint = self.runtime.read(cx).active_workspace_hint.clone();
        let runtime = self.runtime.read(cx);
        let sessions = match runtime.sessions.as_ref() {
            Some(sessions) => sessions,
            None => return,
        };
        if let Some(workspaces) = workspaces_model.as_ref() {
            self.ensure_workspace_invalidation_pump(&sessions, workspaces, cx);
        }
        let list = sessions.list_snapshot();
        let workspace_snapshot = workspaces_model.as_ref().map(|model| model.snapshot());
        let search_result_limit = sessions.search_result_limit;
        let snapshot = project_browser_snapshot(
            &list,
            workspace_snapshot.as_ref(),
            &self.workspace_view_store,
            search_result_limit,
            self.workspace_search_request,
        );
        let runtime_state = self.runtime.read(cx);
        let active_session_id = runtime_state.active_session_id.clone();
        let Some(sessions) = runtime_state.sessions.clone() else {
            return;
        };
        let api_list = sessions.list_snapshot();
        let list = ui_session_list(&api_list, active_session_id.as_ref());
        let workspace_snapshot = runtime_state
            .workspaces
            .as_ref()
            .map(|workspaces| workspaces.snapshot());
        let view = self.workspace_view_store.state().clone();
        let statuses = list
            .by_id
            .iter()
            .map(|(id, summary)| {
                (
                    id.clone(),
                    ui_workspace_model::SessionStatus {
                        running: summary.running,
                        ..ui_workspace_model::SessionStatus::default()
                    },
                )
            })
            .collect();
        let workspace_ready = workspace_snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.phase == workspace_api::WorkspaceListPhase::Ready
                && snapshot.state != workspace_api::WorkspaceLoadState::Loading
        });
        let workspace_phase_ready = workspace_snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.phase == workspace_api::WorkspaceListPhase::Ready);
        let snapshot = BrowserSnapshot {
            wide: self.sidebar_open && !self.sidebar_state.collapsed,
            panel_active: self.sidebar_state.active_panel_id.is_some(),
            list,
            statuses,
            workspaces: workspace_snapshot
                .as_ref()
                .map(ui_workspace_views)
                .unwrap_or_default(),
            workspace_ready,
            workspace_phase_ready,
            archived_session_ids: workspace_snapshot
                .as_ref()
                .map(|snapshot| snapshot.archived_session_ids.clone())
                .unwrap_or_default(),
            pinned_session_ids: workspace_snapshot
                .as_ref()
                .map(|snapshot| snapshot.pinned_session_ids.clone())
                .unwrap_or_default(),
            group_by: view.group_by,
            order_by: view.order_by,
            archived_filter: view.archived_filter,
            group_expansion: view.group_expansion,
            session_order_by_account: view.session_order_by_account,
            directory_flow_available: true,
            search_result_limit: api::SESSION_SEARCH_RESULT_LIMIT,
            home: std::env::var("HOME").ok(),
            ..self.workspace_snapshot.clone()
        };
        if snapshot != self.workspace_snapshot {
            self.workspace_snapshot = snapshot;
            self.publish_workspace_snapshot(cx);
        }
        self.rebind_file_workspace(
            workspace_snapshot.as_ref(),
            &list,
            active_session_id.as_ref(),
            active_workspace_hint.as_ref(),
            cx,
        );
    }

    fn invalidate_file_workspace(&mut self, cx: &mut Context<Self>) {
        self.file_workspace_generation = self.file_workspace_generation.wrapping_add(1);
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.document_generation = self.document_generation.wrapping_add(1);
        self.search_generation = self.search_generation.wrapping_add(1);
        self.scan_pending = false;
        self.pending_search = None;
        self.pending_document_load = false;
        self.base_entries = Vec::new();
        self.loaded_dirs.clear();
        self.files_query = String::new();
        self.selected_file = None;
        self.operation = None;
        self.active_preview_id = None;
        self.preview_tab = TextTabState::default();
        self.preview_zoom = ZoomPreference::default();
        self.workspace_truncated = false;
        self.workspace_status = None;
        self.files_navigator.update(cx, |view, cx| {
            view.controller.replace_entries(Vec::new());
            view.controller.set_query("");
            view.controller.clear_selection();
            cx.notify();
        });
        self.update_document_snapshot(cx);
    }

    fn rebind_file_workspace(
        &mut self,
        workspace_snapshot: Option<&workspace_api::WorkspaceSnapshot>,
        sessions: &api::SessionListState,
        active_session_id: Option<&api::SessionId>,
        workspace_hint: Option<&WorkspaceSessionHint>,
        cx: &mut Context<Self>,
    ) {
        let target = file_workspace_target_with_hint(
            workspace_hint,
            workspace_snapshot,
            sessions,
            active_session_id,
        );
        let key = match &target {
            FileWorkspaceTarget::Manual => MANUAL_FILE_WORKSPACE_KEY.to_owned(),
            FileWorkspaceTarget::Rooted { key, .. } => key.clone(),
            FileWorkspaceTarget::Unresolved => UNRESOLVED_FILE_WORKSPACE_KEY.to_owned(),
        };
        if self.file_workspace_key.as_deref() == Some(key.as_str()) {
            return;
        }
        let binding = match target {
            FileWorkspaceTarget::Manual => Some(self.manual_workspace.clone()),
            FileWorkspaceTarget::Rooted { path, .. } => Some(WorkspaceBackend::for_root(&path)),
            FileWorkspaceTarget::Unresolved => None,
        };

        self.invalidate_file_workspace(cx);
        self.file_workspace_key = Some(key);
        match binding {
            Some(Ok(backend)) => {
                *self.open_path_cell.borrow_mut() = Some(backend.root().display().to_string());
                self.workspace = Some(backend);
                self.workspace_error = None;
            }
            Some(Err(error)) => {
                *self.open_path_cell.borrow_mut() = None;
                self.workspace = None;
                self.workspace_error = Some(error);
            }
            None => {
                *self.open_path_cell.borrow_mut() = None;
                self.workspace = None;
                self.workspace_error = None;
            }
        }
        self.update_open_target(cx);
        if self.workspace.is_some() {
            self.refresh_workspace(cx);
        }
        cx.notify();
    }

    fn publish_workspace_snapshot(&mut self, cx: &mut Context<Self>) {
        self.workspace_dirty = true;
        cx.notify();
    }

    /// Show one bounded Workspace notice. A newer gesture replaces the older
    /// string rather than accumulating toast history in the shell.
    fn show_workspace_notice(&mut self, message: String, cx: &mut Context<Self>) {
        self.workspace_notice = Some(message);
        self.workspace_notice_generation = self.workspace_notice_generation.wrapping_add(1);
        let generation = self.workspace_notice_generation;
        self.workspace_notice_timer = Some(cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_secs(4)).await;
            let _ = this.update(cx, |this, cx| {
                if this.workspace_notice_generation == generation {
                    this.workspace_notice = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn set_workspace_group_expanded(&mut self, key: &str, expanded: bool, cx: &mut Context<Self>) {
        self.workspace_view_store.set_group_expanded(key, expanded);
        self.publish_workspace_snapshot(cx);
    }

    /// Bridge Session-catalog and Workspace-model invalidations into window
    /// renders. Both models notify synchronously from whichever task commits
    /// the mutation, so the listeners only wake a coalescing pump that renders
    /// at most one frame per 50ms quantum. The registrations die with the
    /// app-lifetime models; the key tracks instance replacement across backend
    /// reconnects so a fresh pair re-arms the pump exactly once.
    fn ensure_workspace_invalidation_pump(
        &mut self,
        sessions: &Arc<ClientSessions>,
        workspaces: &Arc<ClientWorkspaceModel>,
        cx: &mut Context<Self>,
    ) {
        let key = Arc::as_ptr(workspaces) as usize;
        if self.workspace_invalidation_key == key {
            return;
        }
        self.workspace_invalidation_key = key;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        let session_tx = tx.clone();
        let sessions_unsubscriber = sessions.subscribe_list(Arc::new(move || {
            let _ = session_tx.send(());
        }));
        // The disposer only runs when called; dropping it keeps the
        // registration for the model's app lifetime.
        drop(sessions_unsubscriber);
        let workspace_unsubscriber = workspaces.subscribe(Arc::new(move || {
            let _ = tx.send(());
        }));
        drop(workspace_unsubscriber);
        cx.spawn(async move |entity, cx| {
            while rx.recv().await.is_some() {
                Timer::after(Duration::from_millis(50)).await;
                while rx.try_recv().is_ok() {}
                if entity.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    // ---- Workspace session row actions (WTB-004) ---------------------------

    fn show_workspace_notice(&mut self, notice: RowToast, cx: &mut Context<Self>) {
        self.workspace_toast_seq = self.workspace_toast_seq.wrapping_add(1);
        let state = notice.at_seq(self.workspace_toast_seq);
        let filter_visible =
            self.workspace_view_store.state().archived_filter != ArchivedFilter::Default;
        self.workspace_toast
            .update(cx, |toast, cx| toast.show(state, filter_visible, cx));
    }

    fn open_session_or_archived_notice(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let archived = self
            .runtime
            .read(cx)
            .workspaces
            .as_ref()
            .is_some_and(|workspaces| {
                workspaces
                    .snapshot()
                    .archived_session_ids
                    .iter()
                    .any(|id| id == session_id)
            });
        if archived {
            self.show_workspace_notice(RowToast::ArchivedNotOpenable, cx);
        } else {
            self.select_workspace_session(session_id, cx);
        if let Some(workspace_snapshot) = workspace_snapshot {
            self.rebind_file_workspace(
                &workspace_snapshot,
                &api_list,
                active_session_id.as_ref(),
                cx,
            );
        }
    }

    fn pin_workspace_session(&mut self, session_id: &str, pinned: bool, cx: &mut Context<Self>) {
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        let id = session_id.to_owned();
        cx.spawn(async move |this, cx| {
            let result = if pinned {
                workspaces.pin_session(id.clone()).await
            } else {
                workspaces.unpin_session(id.clone()).await
            };
            if let workspace_api::RemoteResult::Err(error) = result {
                eprintln!(
                    "dsh-gpui: session pin toggle rejected: {}: {}",
                    error.code, error.message
                );
                let _ = this.update(cx, |this, cx| {
                    this.show_workspace_notice(
                        if pinned {
                            RowToast::PinFailed
                        } else {
                            RowToast::UnpinFailed
                        },
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    fn archive_workspace_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let runtime = self.runtime.read(cx);
        let (Some(workspaces), Some(sessions)) =
            (runtime.workspaces.clone(), runtime.sessions.clone())
        else {
            return;
        };
        let id = session_id.to_owned();
        cx.spawn(async move |this, cx| {
            match workspaces.archive_session(id.clone(), false).await {
                workspace_api::RemoteResult::Ok(_) => {
                    let _ = this.update(cx, |this, cx| {
                        this.show_workspace_notice(
                            RowToast::Archived {
                                session_id: id.clone(),
                                message: None,
                                tone: None,
                            },
                            cx,
                        );
                    });
                }
                workspace_api::RemoteResult::Err(error) => {
                    if error.code == "workspace/session-active" {
                        let activity = error
                            .details
                            .get("activity")
                            .cloned()
                            .and_then(|value| {
                                serde_json::from_value::<Vec<workspace_api::SessionActivity>>(
                                    value,
                                )
                                .ok()
                            })
                            .unwrap_or_default()
                            .into_iter()
                            .map(|entry| {
                                dsh_client_ui_workspace::units::u163b::contract::SessionActivity {
                                    kind: entry.kind,
                                    items: entry
                                        .items
                                        .unwrap_or_default()
                                        .into_iter()
                                        .map(|item| {
                                            dsh_client_ui_workspace::units::u163b::contract::SessionActivityItem {
                                                id: item.id,
                                                label: item.label,
                                            }
                                        })
                                        .collect(),
                                }
                            })
                            .collect();
                        let list = sessions.list_snapshot();
                        let title = list
                            .by_id
                            .get(&api::SessionId::new(id.clone()))
                            .map(|summary| summary.display_title.clone())
                            .unwrap_or_else(|| id.clone());
                        let _ = this.update(cx, |this, cx| {
                            this.archive_confirm_dialog.update(cx, |dialog, cx| {
                                dialog.open(
                                    &SessionArchiveConfirmRequest {
                                        session_id: id.clone(),
                                        display_title: title,
                                        activity,
                                    },
                                    cx,
                                )
                            });
                        });
                    } else {
                        eprintln!(
                            "dsh-gpui: session archive rejected: {}: {}",
                            error.code, error.message
                        );
                    }
                }
            }
        })
        .detach();
    }

    fn stop_and_archive_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        let id = session_id.to_owned();
        cx.spawn(
            async move |this, cx| match workspaces.archive_session(id.clone(), true).await {
                workspace_api::RemoteResult::Ok(_) => {
                    let _ = this.update(cx, |this, cx| {
                        this.archive_confirm_dialog
                            .update(cx, |dialog, cx| dialog.hop_resolved(cx));
                        this.show_workspace_notice(
                            RowToast::StoppedAndArchived {
                                session_id: id.clone(),
                                message: None,
                                tone: None,
                            },
                            cx,
                        );
                    });
                }
                workspace_api::RemoteResult::Err(error) => {
                    let message = format!("{}: {}", error.code, error.message);
                    let _ = this.update(cx, |this, cx| {
                        this.archive_confirm_dialog
                            .update(cx, |dialog, cx| dialog.hop_rejected(message, cx));
                    });
                }
            },
        )
        .detach();
    }

    fn unarchive_workspace_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        let id = session_id.to_owned();
        cx.spawn(async move |_, _| {
            if let workspace_api::RemoteResult::Err(error) =
                workspaces.unarchive_session(id.clone()).await
            {
                eprintln!(
                    "dsh-gpui: session unarchive rejected: {}: {}",
                    error.code, error.message
                );
            }
        })
        .detach();
    }

    fn confirm_session_rename(&mut self, session_id: &str, title: &str, cx: &mut Context<Self>) {
        let Some(sessions) = self.runtime.read(cx).sessions.clone() else {
            return;
        };
        let id = api::SessionId::new(session_id);
        let title = title.to_owned();
        cx.spawn(async move |this, cx| {
            let result: Result<(), String> = async {
                if let Some(binding) = sessions.binding(&id) {
                    return match binding.session.rename(title.clone()).await {
                        api::RemoteResult::Ok(_) => Ok(()),
                        api::RemoteResult::Err(failure) => {
                            Err(format!("{}: {}", failure.code, failure.message))
                        }
                    };
                }
                let reference = sessions
                    .retain(
                        SessionTarget::Session(id.clone()),
                        "workspaceOperation",
                        vec![],
                        Some(false),
                        None,
                    )
                    .map_err(|error| error.to_string())?;
                let outcome = match reference.binding() {
                    Ok(binding) => match binding.session.rename(title.clone()).await {
                        api::RemoteResult::Ok(_) => Ok(()),
                        api::RemoteResult::Err(failure) => {
                            Err(format!("{}: {}", failure.code, failure.message))
                        }
                    },
                    Err(error) => Err(error.to_string()),
                };
                reference.release();
                outcome
            }
            .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.session_rename_dialog
                        .update(cx, |dialog, cx| dialog.hop_resolved(cx));
                }
                Err(message) => {
                    this.session_rename_dialog
                        .update(cx, |dialog, cx| dialog.hop_rejected(message, cx));
                }
            });
        })
        .detach();
    }

    fn fork_workspace_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let runtime = self.runtime.read(cx);
        let (Some(sessions), Some(terminals)) =
            (runtime.sessions.clone(), runtime.terminals.clone())
        else {
            return;
        };
        let runtime_entity = self.runtime.clone();
        let id = api::SessionId::new(session_id);
        let source_id = session_id.to_owned();
        cx.spawn(async move |this, cx| {
            match sessions
                .fork(id.clone(), None, true, Some(false), None)
                .await
            {
                Ok(child_id) => {
                    let _ = cx.update(|cx| {
                        install_session_runtime(runtime_entity, sessions, terminals, child_id, cx)
                    });
                }
                Err(error) => {
                    if error.rpc_error.code == "session/migration-required" {
                        let _ = this.update(cx, |this, cx| {
                            this.show_workspace_notice(
                                RowToast::ForkRequiresOpen {
                                    session_id: source_id.clone(),
                                },
                                cx,
                            );
                        });
                    } else {
                        eprintln!(
                            "dsh-gpui: session fork rejected: {}: {}",
                            error.rpc_error.code, error.rpc_error.message
                        );
                    }
                }
            }
        })
        .detach();
    }

    fn insert_workspace_before(
        &mut self,
        workspace_id: String,
        anchor: Option<String>,
        workspace_snapshot: &workspace_api::WorkspaceSnapshot,
        sessions: &api::SessionListState,
        active_session_id: Option<&api::SessionId>,
        cx: &mut Context<Self>,
    ) {
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        cx.spawn(async move |_, _| {
            if let workspace_api::RemoteResult::Err(error) =
                workspaces.insert_before(workspace_id, anchor).await
            {
                eprintln!(
                    "dsh-gpui: workspace reorder rejected: {}: {}",
                    error.code, error.message
                );
            }
        let key = format!("workspace:{workspace_id}");
        if self.file_workspace_key.as_deref() == Some(key.as_str()) {
            return;
        }
        match WorkspaceBackend::for_root(&path) {
            Ok(backend) => {
                self.file_workspace_generation = self.file_workspace_generation.wrapping_add(1);
                self.scan_generation = self.scan_generation.wrapping_add(1);
                self.document_generation = self.document_generation.wrapping_add(1);
                self.search_generation = self.search_generation.wrapping_add(1);
                *self.open_path_cell.borrow_mut() = Some(backend.root().display().to_string());
                self.workspace = Some(backend);
                self.file_workspace_key = Some(key);
                self.workspace_error = None;
                self.base_entries.clear();
                self.loaded_dirs.clear();
                self.loaded_dirs.insert(String::new());
                self.files_query.clear();
                self.selected_file = None;
                self.operation = None;
                self.active_preview_id = None;
                self.preview_tab = TextTabState::default();
                self.preview_zoom = ZoomPreference::default();
                self.files_navigator.update(cx, |view, _cx| {
                    view.controller.set_query("");
                    view.controller.clear_selection();
                });
                self.apply_file_entries(Vec::new(), false, cx);
                self.update_document_snapshot(cx);
                self.update_open_target(cx);
                self.refresh_workspace(cx);
            }
            Err(error) => {
                self.workspace_error = Some(error);
            }
        }
    }

    fn search_workspace_sessions(&mut self, query: &str, cx: &mut Context<Self>) {
        let Some(sessions) = self.runtime.read(cx).sessions.clone() else {
            return;
        };
        if let Some(cancel) = self.workspace_search_cancel.take() {
            cancel.cancel();
        }
        let cancel = api::CancelToken::new();
        self.workspace_search_cancel = Some(cancel.clone());
        let query = query.to_owned();
        let browser = self.workspace_browser.clone();
        let handle = self.runtime_handle.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        handle.spawn(async move {
            let result = sessions.search(query.clone(), cancel).await;
            let _ = tx.send((query, result));
        });
        cx.spawn(async move |_, cx| {
            let Ok((query, result)) = rx.await else {
                return;
            };
            let _ = browser.update(cx, |browser, cx| match result {
                Ok(value) => browser.complete_remote_search(
                    &query,
                    ui_workspace_model::ContentSearchPage {
                        items: value
                            .items
                            .into_iter()
                            .map(|item| ui_workspace_model::SessionSearchResultItem {
                                session_id: item.session_id.to_string(),
                                snippet: item.snippet,
                            })
                            .collect(),
                        has_more: value.has_more,
                    },
                    cx,
                ),
                Err(_) => browser.fail_remote_search(&query, cx),
            });
        })
        .detach();
    }

    fn run_workspace_content_search(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(sessions) = self.runtime.read(cx).sessions.clone() else {
            return;
        };
        let browser = self.workspace_browser.clone();
        cx.spawn(async move |_, cx| {
            let result = sessions
                .search(query.clone(), api::CancelToken::new())
                .await;
            let _ = browser.update(cx, |browser, cx| match result {
                api::RemoteResult::Ok(value) => {
                    browser.complete_remote_search(
                        &query,
                        ui_workspace_model::ContentSearchPage {
                            items: value
                                .items
                                .into_iter()
                                .map(|item| ui_workspace_model::SessionSearchResultItem {
                                    session_id: item.session_id.as_str().to_owned(),
                                    snippet: item.snippet,
                                })
                                .collect(),
                            has_more: value.has_more,
                        },
                        cx,
                    );
                }
                api::RemoteResult::Err(_) => browser.fail_remote_search(&query, cx),
            });
        })
        .detach();
    }

    fn handle_workspace_browser_event(
        &mut self,
        event: WorkspaceBrowserEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            WorkspaceBrowserEvent::OpenSession(session) => {
                self.select_workspace_session(&session, cx);
            }
            WorkspaceBrowserEvent::NotifyArchivedNotOpenable => {
                self.show_workspace_notice(RowToast::ArchivedNotOpenable, cx);
            }
            WorkspaceBrowserEvent::SetGroupExpanded { key, expanded } => {
                self.set_workspace_group_expanded(&key, expanded, cx);
            }
            WorkspaceBrowserEvent::SetSessionOrder { account_key, order } => {
                let initial = self
                    .workspace_view_store
                    .state()
                    .session_order_by_account
                    .clone();
                self.workspace_view_store
                    .set_session_order(account_key, order, &initial);
                self.publish_workspace_snapshot(cx);
            }
            WorkspaceBrowserEvent::InsertWorkspaceBefore {
                workspace_id,
                anchor,
            } => {
                self.insert_workspace_before(workspace_id, anchor, cx);
            }
            WorkspaceBrowserEvent::StartSession(workspace_id) => {
                self.start_workspace_session(workspace_id, cx);
            }
            WorkspaceBrowserEvent::RequestSearch => {
                self.workspace_search_request = self.workspace_search_request.wrapping_add(1);
                self.publish_workspace_snapshot(cx);
            }
            WorkspaceBrowserEvent::RequestAddWorkspace => self.add_workspace(cx),
            WorkspaceBrowserEvent::CloseAddWorkspace => {}
            WorkspaceBrowserEvent::ExpandSidebar => {
                self.sidebar_open = true;
                if self.sidebar_state.collapsed {
                    self.sidebar_state.toggle_collapsed();
                }
                cx.notify();
            }
            WorkspaceBrowserEvent::RemoteSearchRequested(query) => {
                self.run_workspace_content_search(query, cx);
            }
            WorkspaceBrowserEvent::UnarchiveSession(session_id) => {
                self.unarchive_workspace_session(&session_id, cx);
            }
            WorkspaceBrowserEvent::ArchiveSession(session_id) => {
                self.archive_workspace_session(&session_id, cx);
            }
            WorkspaceBrowserEvent::PinSession(session_id) => {
                self.pin_workspace_session(&session_id, true, cx);
            }
            WorkspaceBrowserEvent::UnpinSession(session_id) => {
                self.pin_workspace_session(&session_id, false, cx);
            }
            WorkspaceBrowserEvent::RenameSessionRequest {
                session_id,
                current_title,
            } => {
                self.session_rename_dialog.update(cx, |dialog, cx| {
                    dialog.open(
                        &SessionRenameTarget {
                            session_id,
                            current_title,
                        },
                        cx,
                    )
                });
            }
            WorkspaceBrowserEvent::SetGroupBy(mode) => {
                self.workspace_view_store.set_group_by(mode);
                self.publish_workspace_snapshot(cx);
            }
            WorkspaceBrowserEvent::SetOrderBy(mode) => {
                let initial = self
                    .workspace_view_store
                    .state()
                    .session_order_by_account
                    .clone();
                self.workspace_view_store.set_order_by(mode, &initial);
                self.publish_workspace_snapshot(cx);
            }
            WorkspaceBrowserEvent::SetArchivedFilter(filter) => {
                self.workspace_view_store.set_archived_filter(filter);
                self.publish_workspace_snapshot(cx);
            }
            WorkspaceBrowserEvent::RetainAccountKeys(keys) => {
                self.workspace_view_store.retain_account_keys(&keys);
            }
            WorkspaceBrowserEvent::SyncSessionOrders(orders) => {
                self.workspace_view_store.sync_session_orders(&orders);
            }
            WorkspaceBrowserEvent::CopySessionId(session_id) => {
                cx.write_to_clipboard(ClipboardItem::new_string(session_id));
                self.show_workspace_notice(RowToast::SessionIdCopied, cx);
            }
            WorkspaceBrowserEvent::ForkSession(session_id) => {
                self.fork_workspace_session(&session_id, cx);
            }
        }
    }

    fn select_workspace_session(&mut self, session: &str, cx: &mut Context<Self>) {
        self.composer_stats_open = ComposerStatsOpen::default();
        self.workspace_snapshot.selected_session = Some(session.to_owned());
        self.publish_workspace_snapshot(cx);
    fn set_workspace_order_by(&mut self, mode: SessionOrderBy, cx: &mut Context<Self>) {
        let initial_orders = active_browser_session_orders(&self.workspace_snapshot);
        self.workspace_view_store
            .set_order_by(mode, &initial_orders);
        self.sync_workspace_sessions(cx);
    }

    fn set_workspace_session_order(
        &mut self,
        account_key: &str,
        order: &[String],
        cx: &mut Context<Self>,
    ) {
        let initial_orders = active_browser_session_orders(&self.workspace_snapshot);
        self.workspace_view_store.set_session_order(
            account_key.to_owned(),
            order.to_vec(),
            &initial_orders,
        );
        self.sync_workspace_sessions(cx);
    }

    fn move_workspace(&mut self, workspace_id: &str, anchor: Option<&str>, cx: &mut Context<Self>) {
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        let workspace_id = workspace_id.to_owned();
        let before_workspace_id = anchor.map(str::to_owned);
        self.runtime_handle.spawn(async move {
            if let workspace_api::RemoteResult::Err(error) = workspaces
                .insert_before(workspace_id, before_workspace_id)
                .await
            {
                eprintln!("workspace move failed: {}: {}", error.code, error.message);
            }
        });
    }

    fn unarchive_workspace_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        let session_id = session_id.to_owned();
        self.runtime_handle.spawn(async move {
            let _ = workspaces.unarchive_session(session_id).await;
        });
    }

    fn archive_workspace_session(
        &mut self,
        session_id: &str,
        stop_activity: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        let session_id = session_id.to_owned();
        self.runtime_handle.spawn(async move {
            let _ = workspaces.archive_session(session_id, stop_activity).await;
        });
    }

    fn pin_workspace_session(&mut self, session_id: &str, pin: bool, cx: &mut Context<Self>) {
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        let session_id = session_id.to_owned();
        self.runtime_handle.spawn(async move {
            if pin {
                let _ = workspaces.pin_session(session_id).await;
            } else {
                let _ = workspaces.unpin_session(session_id).await;
            }
        });
    }

    fn rename_workspace_session(
        &mut self,
        session_id: &str,
        current_title: &str,
        cx: &mut Context<Self>,
    ) {
        self.session_rename.update(cx, |dialog, cx| {
            dialog.open(
                &SessionRenameTarget {
                    session_id: session_id.to_owned(),
                    current_title: current_title.to_owned(),
                },
                cx,
            );
        });
    }

    fn perform_session_rename(
        &mut self,
        dialog: Entity<SessionRenameView>,
        session_id: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(sessions) = self.runtime.read(cx).sessions.clone() else {
            return;
        };
        let session_id = api::SessionId::new(session_id);
        let title = title.to_owned();
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.runtime_handle.spawn(async move {
            let result = match sessions.binding(&session_id) {
                Some(binding) => binding
                    .session
                    .rename(title)
                    .await
                    .map(|_| ())
                    .map_err(|error| error.to_string()),
                None => Err("session is not open".to_owned()),
            };
            let _ = tx.send(result);
        });
        cx.spawn(async move |_, cx| {
            let Ok(result) = rx.await else { return };
            let _ = dialog.update(cx, |dialog, cx| match result {
                Ok(()) => dialog.hop_resolved(cx),
                Err(error) => dialog.hop_rejected(error, cx),
            });
        })
        .detach();
    }

    fn select_workspace_session(&mut self, session: &str, cx: &mut Context<Self>) {
        let runtime_state = self.runtime.read(cx);
        let Some((sessions, terminals)) = runtime_state
            .sessions
            .clone()
            .zip(runtime_state.terminals.clone())
        else {
            return;
        };
        let runtime_entity = self.runtime.clone();
        let session_id = api::SessionId::new(session);
        cx.spawn(async move |_, cx| {
            let _ = cx.update(|cx| {
                install_session_runtime(runtime_entity, sessions, terminals, session_id, cx)
        };
        let runtime_entity = self.runtime.clone();
        let session_id = api::SessionId::new(session);
        cx.spawn(async move |_, cx| {
            let _ = cx.update(|cx| {
                install_session_runtime(runtime_entity, sessions, terminals, session_id, None, cx)
            });
        })
        .detach();
    }

    fn new_session(&mut self, _: &NewSession, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_session(cx);
        let focus = self.composer.read(cx).focus_handle(cx);
        window.focus(&focus);
        cx.notify();
    }

    fn submit_composer(&mut self, cx: &mut Context<Self>) {
        let body = self.composer.read(cx).draft().text().trim().to_owned();
        if body.is_empty() {
            return;
        }
        self.runtime
            .update(cx, |runtime, _| runtime.send_text(body));
        cx.notify();
    }

    fn toggle_terminal(&mut self, _: &ToggleTerminal, _: &mut Window, cx: &mut Context<Self>) {
        self.terminal_sidebar.toggle_expanded();
        cx.notify();
    }

    fn new_terminal(&mut self, _: &NewTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.open_terminal(None, window, cx);
    }

    fn open_terminal(
        &mut self,
        shell_path: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_terminal_session();
        let Some(service) = self.ensure_terminal_service(cx) else {
            self.terminal_error = Some("Host terminal controller is not connected".into());
            self.terminal_sidebar.layout.expanded = true;
            self.terminal_sidebar.hidden = false;
            cx.notify();
            return;
        };
        let shell = shell_path.or_else(|| self.terminal_selected_shell.clone());
        if let Some(shell) = shell.as_deref() {
            service.select_shell(shell);
        }
        let content_id = uuid::Uuid::new_v4().to_string();
        let key = self.terminal_sidebar.open_content(
            "terminal",
            Some(format!("sidebar://terminal/{content_id}")),
            Some(content_id.clone()),
            None,
        );
        let session = self.terminal_sidebar.session_id.clone();
        let view = service.view(&session, &key, &content_id, None, shell);
        self.terminal_views
            .insert((session.clone(), key.clone()), Arc::clone(&view));
        self.terminal_presentations
            .entry((session, key.clone()))
            .or_default()
            .mount(&view);
        self.terminal_error = None;
        self.terminal_sidebar.layout.primary.active = Some(key);
        self.sync_terminal_retention();
        self.ensure_terminal_watch();
        window.focus(&self.terminal_focus);
        cx.notify();
    }

    fn ensure_terminal_service(&mut self, cx: &mut Context<Self>) -> Option<Arc<ClientTerminals>> {
        if self.terminals.is_none() {
            self.terminals = self.runtime.read(cx).terminals.clone();
        }
        let service = self.terminals.clone()?;
        if self.runtime.read(cx).session_runtime.is_none() {
            return self.terminals.clone();
        }
        if !self.terminal_shells_requested {
            self.terminal_shells_requested = true;
            let session = self.terminal_sidebar.session_id.clone();
            let cancellation = TerminalCancelToken::new();
            cx.spawn(async move |entity, cx| {
                let result = service.launch_shells(&session, &cancellation).await;
                let _ = entity.update(cx, |this, cx| {
                    match result {
                        Ok(choices) => {
                            this.terminal_shells = choices.shells;
                            this.terminal_selected_shell = choices.selected_shell;
                            this.terminal_error = None;
                        }
                        Err(error) => {
                            this.terminal_error = Some(error);
                        }
                    }
                    this.terminal_shells_requested = false;
                    cx.notify();
                });
            })
            .detach();
        }
        self.terminals.clone()
    }

    fn sync_terminal_session(&mut self) {
        let session = self.session_id.0.clone();
        if self.terminal_sidebar.session_id == session {
            return;
        }
        let previous = self.terminal_sidebar.session_id.clone();
        self.terminal_layouts
            .insert(previous, self.terminal_sidebar.layout.clone());
        self.terminal_sidebar.layout = self.terminal_layouts.remove(&session).unwrap_or_default();
        self.terminal_sidebar.session_id = session;
        self.terminal_sidebar.hidden = !self.terminal_sidebar.layout.expanded;
        self.sync_terminal_retention();
    }

    fn terminal_content_for_key(&self, key: &str) -> Option<String> {
        let panes = [&self.terminal_sidebar.layout.primary]
            .into_iter()
            .chain(self.terminal_sidebar.layout.secondary.iter())
            .chain(self.terminal_sidebar.layout.floating.values());
        for pane in panes {
            if let Some(tab) = pane.tabs.iter().find(|tab| occurrence_key(tab) == key) {
                return tab.content_key.clone();
            }
        }
        None
    }

    fn ensure_terminal_view(&mut self, key: &str) -> Option<Arc<TerminalView>> {
        let session = self.terminal_sidebar.session_id.clone();
        let cache_key = (session.clone(), key.to_owned());
        if let Some(view) = self.terminal_views.get(&cache_key) {
            return Some(Arc::clone(view));
        }
        let content_id = self.terminal_content_for_key(key)?;
        let service = self.terminals.clone()?;
        let view = service.view(&session, key, &content_id, None, None);
        self.terminal_views
            .insert(cache_key.clone(), Arc::clone(&view));
        self.terminal_presentations
            .entry(cache_key)
            .or_default()
            .mount(&view);
        Some(view)
    }

    fn select_terminal_tab(&mut self, key: &str) {
        if self
            .terminal_sidebar
            .layout
            .primary
            .tabs
            .iter()
            .any(|tab| occurrence_key(tab) == key)
        {
            self.terminal_sidebar.layout.primary.active = Some(key.into());
        } else if let Some(secondary) = &mut self.terminal_sidebar.layout.secondary
            && secondary.tabs.iter().any(|tab| occurrence_key(tab) == key)
        {
            secondary.active = Some(key.into());
        } else {
            for pane in self.terminal_sidebar.layout.floating.values_mut() {
                if pane.tabs.iter().any(|tab| occurrence_key(tab) == key) {
                    pane.active = Some(key.into());
                    break;
                }
            }
        }
        let _ = self.ensure_terminal_view(key);
    }

    fn close_terminal_tab(&mut self, key: &str) {
        let session = self.terminal_sidebar.session_id.clone();
        let content_id = self.terminal_content_for_key(key);
        if let (Some(service), Some(content_id)) = (self.terminals.clone(), content_id) {
            service.close(&session, key, &content_id, None);
        }
        if let Some(presentation) = self
            .terminal_presentations
            .get_mut(&(session.clone(), key.to_owned()))
        {
            presentation.unmount();
        }
        self.terminal_presentations
            .remove(&(session.clone(), key.to_owned()));
        self.terminal_views
            .remove(&(session.clone(), key.to_owned()));
        self.terminal_scrolls.remove(&(session, key.to_owned()));
        self.terminal_sidebar.close(key);
        self.sync_terminal_retention();
    }

    fn active_terminal(&mut self) -> Option<(String, Arc<TerminalView>)> {
        let key = self
            .terminal_sidebar
            .layout
            .primary
            .active
            .clone()
            .or_else(|| {
                self.terminal_sidebar
                    .layout
                    .secondary
                    .as_ref()
                    .and_then(|pane| pane.active.clone())
            })?;
        let view = self.ensure_terminal_view(&key)?;
        Some((key, view))
    }

    fn write_terminal_input(&mut self, data: &str, typed: bool, cx: &mut Context<Self>) {
        let Some((_, view)) = self.active_terminal() else {
            return;
        };
        view.write(data, typed);
        cx.notify();
    }

    fn terminal_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let paste =
            (ks.modifiers.platform || ks.modifiers.control) && ks.key.eq_ignore_ascii_case("v");
        if paste {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.write_terminal_input(&text, true, cx);
            }
            cx.stop_propagation();
            return;
        }
        if ks.modifiers.platform || ks.modifiers.alt {
            return;
        }
        let data = if ks.modifiers.control && ks.key.len() == 1 {
            let byte = ks.key.as_bytes()[0].to_ascii_lowercase();
            match byte {
                b'a'..=b'z' => Some(char::from(byte - b'a' + 1).to_string()),
                b'[' => Some("\x1b".into()),
                b'\\' => Some("\x1c".into()),
                b']' => Some("\x1d".into()),
                _ => None,
            }
        } else {
            match ks.key.as_str() {
                "enter" => Some("\r".into()),
                "backspace" => Some("\x7f".into()),
                "tab" => Some("\t".into()),
                "escape" => Some("\x1b".into()),
                "up" => Some("\x1b[A".into()),
                "down" => Some("\x1b[B".into()),
                "right" => Some("\x1b[C".into()),
                "left" => Some("\x1b[D".into()),
                "home" => Some("\x1b[H".into()),
                "end" => Some("\x1b[F".into()),
                "pageup" => Some("\x1b[5~".into()),
                "pagedown" => Some("\x1b[6~".into()),
                "delete" => Some("\x1b[3~".into()),
                _ => ks.key_char.clone(),
            }
        };
        let Some(data) = data else {
            return;
        };
        let typed = dsh_client_ui_sidebar_terminal::units::u168c::is_typed_input(&data, 0);
        self.write_terminal_input(&data, typed, cx);
        cx.stop_propagation();
    }

    fn close_key_in_layout(layout: &mut SidebarRightLayout, key: &str) -> bool {
        let mut closed = close_tab(&mut layout.primary, key).is_some();
        if let Some(secondary) = &mut layout.secondary {
            closed |= close_tab(secondary, key).is_some();
        }
        let floating: Vec<_> = layout.floating.keys().cloned().collect();
        for id in floating {
            if let Some(pane) = layout.floating.get_mut(&id) {
                closed |= close_tab(pane, key).is_some();
                if pane.tabs.is_empty() {
                    layout.floating.remove(&id);
                }
            }
        }
        if closed {
            layout.revision += 1;
        }
        closed
    }

    fn terminal_layout_mut(&mut self, session: &str) -> &mut SidebarRightLayout {
        if self.terminal_sidebar.session_id == session {
            &mut self.terminal_sidebar.layout
        } else {
            self.terminal_layouts.entry(session.to_owned()).or_default()
        }
    }

    fn apply_terminal_roster(&mut self, session: String, terminals: Vec<WebTerminalInfo>) {
        let Some(service) = self.terminals.clone() else {
            return;
        };
        let listed: BTreeSet<String> = terminals.iter().map(|info| info.id.clone()).collect();
        let controlled: BTreeSet<String> = terminals
            .iter()
            .filter(|info| {
                info.origin == HostTerminalParty::Agent && info.control == HostTerminalParty::Agent
            })
            .map(|info| info.id.clone())
            .collect();
        let ended: BTreeSet<String> = self
            .terminal_agent_controlled
            .get(&session)
            .cloned()
            .unwrap_or_default()
            .difference(&listed)
            .cloned()
            .collect();
        self.terminal_agent_controlled
            .insert(session.clone(), controlled);

        if !ended.is_empty() {
            let mut closing = Vec::new();
            {
                let layout = self.terminal_layout_mut(&session);
                let panes = [&layout.primary]
                    .into_iter()
                    .chain(layout.secondary.iter())
                    .chain(layout.floating.values());
                for pane in panes {
                    for tab in &pane.tabs {
                        if tab.page != "terminal" {
                            continue;
                        }
                        let bound = tab
                            .content_key
                            .as_deref()
                            .and_then(|content| service.bound_terminal(&session, content));
                        if bound.is_some_and(|id| ended.contains(&id)) {
                            closing.push(occurrence_key(tab));
                        }
                    }
                }
            }
            for key in closing {
                let layout = self.terminal_layout_mut(&session);
                Self::close_key_in_layout(layout, &key);
                self.terminal_views.remove(&(session.clone(), key.clone()));
                self.terminal_presentations
                    .remove(&(session.clone(), key.clone()));
                self.terminal_scrolls
                    .remove(&(session.clone(), key.clone()));
            }
        }

        for info in terminals {
            if info.origin != HostTerminalParty::Agent
                || info.state != HostTerminalProcessState::Running
                || service.is_represented(&session, &info.id)
            {
                continue;
            }
            let content_id = uuid::Uuid::new_v4().to_string();
            let mut tab = SidebarTabState::new(
                "terminal",
                "terminal",
                Some(format!("sidebar://terminal/{content_id}")),
            );
            tab.content_key = Some(content_id.clone());
            let key = {
                let layout = self.terminal_layout_mut(&session);
                let key = open_tab(&mut layout.primary, tab);
                layout.expanded = true;
                layout.revision += 1;
                key
            };
            service.bind(&session, &content_id, &info.id);
            if self.terminal_sidebar.session_id == session {
                self.terminal_sidebar.hidden = false;
                let _ = self.ensure_terminal_view(&key);
            }
        }
        self.sync_terminal_retention();
    }

    fn ensure_terminal_watch(&mut self) {
        let Some(service) = self.terminals.clone() else {
            return;
        };
        let session = self.terminal_sidebar.session_id.clone();
        self.terminal_watches
            .retain(|watched, _| watched == &session);
        if self.terminal_watches.contains_key(&session) {
            return;
        }
        let sender = self.terminal_roster_sender.clone();
        let watched = session.clone();
        let listener: dsh_api_terminal_controller::units::u004c::roster::TerminalRosterListener =
            Arc::new(move |terminals| {
                let _ = sender.send((watched.clone(), terminals.to_vec()));
            });
        let watch = service.watch(&session, listener);
        self.terminal_watches.insert(session, watch);
    }

    fn sync_terminal_retention(&self) {
        let Some(service) = self.terminals.clone() else {
            return;
        };
        let mut layouts = self.terminal_layouts.clone();
        layouts.insert(
            self.terminal_sidebar.session_id.clone(),
            self.terminal_sidebar.layout.clone(),
        );
        let mut tabs = Vec::new();
        for (session, layout) in layouts {
            let panes = [&layout.primary]
                .into_iter()
                .chain(layout.secondary.iter())
                .chain(layout.floating.values());
            for pane in panes {
                for tab in &pane.tabs {
                    if tab.page != "terminal" && tab.id != "terminal" {
                        continue;
                    }
                    if let Some(content_id) = tab.content_key.clone() {
                        tabs.push(TerminalOpenTab {
                            session_id: session.clone(),
                            tab_id: occurrence_key(tab),
                            content_id,
                        });
                    }
                }
            }
        }
        service.retain_tabs(tabs);
    }

    fn terminal_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        for view in self.terminal_views.values() {
            let state = view.state.get_snapshot();
            format!("{:?}", state.phase).hash(&mut hash);
            state.writable.hash(&mut hash);
            state.error.hash(&mut hash);
            state
                .render
                .as_ref()
                .map(|render| render.revision)
                .hash(&mut hash);
            if let Some(info) = state.info.as_ref() {
                format!(
                    "{:?}/{:?}/{:?}/{}/{}/{}",
                    info.state, info.control, info.sandbox_mode, info.cols, info.rows, info.title
                )
                .hash(&mut hash);
            }
        }
        hash.finish()
    }

    fn start_terminal_pump(&mut self, cx: &mut Context<Self>) {
        if self.terminal_pump_started {
            return;
        }
        self.terminal_pump_started = true;
        cx.spawn(async move |view, cx| {
            let mut last = 0_u64;
            loop {
                Timer::after(Duration::from_millis(50)).await;
                let updated = view.update(cx, |this, cx| {
                    let mut dirty = false;
                    while let Ok((session, terminals)) = this.terminal_roster_receiver.try_recv() {
                        this.apply_terminal_roster(session, terminals);
                        dirty = true;
                    }
                    for (key, view) in &this.terminal_views {
                        if let Some(presentation) = this.terminal_presentations.get_mut(key) {
                            presentation.mount(view);
                            let host_state = view.state.get_snapshot();
                            if presentation.apply_render(view.as_ref(), &host_state) {
                                dirty = true;
                            }
                        }
                    }
                    let fingerprint = this.terminal_fingerprint();
                    if dirty || fingerprint != last {
                        last = fingerprint;
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn send(&mut self, _: &SendMessage, _: &mut Window, cx: &mut Context<Self>) {
        self.submit_composer(cx);
        self.composer.update(cx, |input, cx| {
            input.set_draft(Draft::new(""), cx);
            input.set_placeholder(cx.t(ns::CONVERSATION, "placeholder.default"), cx);
        });
    }

    fn sidebar_toggle(&self, wide: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let label = cx.t(
            ns::SIDEBAR,
            if self.sidebar_open {
                "toggle.collapse"
            } else {
                "toggle.open"
            },
        );
        let size = if wide {
            sb::ICON_BUTTON
        } else {
            sb::RAIL_BUTTON
        };
        let p = cx.theme().palette;
        let button = if wide {
            icon_button("sidebar-toggle", "panel-left-outline", 16.0, cx)
        } else {
            div()
                .id("sidebar-toggle")
                .group("rail-toggle")
                .flex()
                .items_center()
                .justify_center()
                .size(px(size))
                .rounded(px(radius::MD))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .child(
                    div()
                        .group_hover("rail-toggle", |s| s.invisible())
                        .child(FishLogo::new(sb::BRAND_MARK)),
                )
                .child(
                    div()
                        .absolute()
                        .invisible()
                        .group_hover("rail-toggle", |s| s.visible())
                        .child(icon("panel-left-outline").size(18.0)),
                )
        };
        let disconnected = matches!(
            self.connection_indicator,
            Some(ConnectionIndicatorState::Connecting | ConnectionIndicatorState::Disconnected)
        );
        let button = if let Some(badge) = desktop_shell::views::render_desktop_update_badge(
            &self.settings_desktop_update,
            disconnected,
            cx.global::<Catalog>().locale(),
            cx,
        ) {
            button.child(badge)
        } else {
            button
        };
        button
            .relative()
            .track_focus(&self.toggle_focus)
            .focus_ring_inset(cx)
            .tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
            .on_click(
                cx.listener(|this, _, window, cx| this.toggle_sidebar(&ToggleSidebar, window, cx)),
            )
    }

    fn new_session_button(&self, wide: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let glass = theme.platform.has_vibrancy();
        let (fill, hover) = if glass {
            (
                p.specific_sidebar_glass_fill,
                p.specific_sidebar_glass_hover,
            )
        } else {
            (p.alias_button_elevated_fill, p.alias_button_floating_hover)
        };
        let label = cx.t(ns::SIDEBAR, "session.new");
        let base = div()
            .id("new-session")
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .cursor_pointer()
            .border(px(sb::NEW_SESSION_BORDER))
            .border_color(p.alias_border_l3)
            .bg(fill)
            .hover(move |s| s.bg(hover))
            .text_color(p.alias_label_primary)
            .track_focus(&self.new_session_focus)
            .focus_ring(cx)
            .on_click(cx.listener(|this, _, window, cx| this.new_session(&NewSession, window, cx)));
        if wide {
            base.flex_1()
                .min_w_0()
                .gap(px(sb::LABEL_GAP))
                .h(px(sb::NEW_SESSION_HEIGHT))
                .px(px(sb::NEW_SESSION_PADDING_X))
                .py(px(sb::NEW_SESSION_PADDING_Y))
                .rounded(px(radius::MD))
                .text_size(px(sb::FONT_SIZE))
                .font_weight(FontWeight::MEDIUM)
                .line_height(px(sb::NEW_SESSION_LINE_HEIGHT))
                .child(
                    icon("new-chat-outline")
                        .medium()
                        .size(16.0)
                        .color(p.alias_label_primary),
                )
                .child(truncated(label))
        } else {
            base.size(px(sb::RAIL_BUTTON))
                .rounded(px(radius::MD))
                .child(
                    icon("new-chat-outline")
                        .size(18.0)
                        .color(p.alias_label_primary),
                )
        }
    }

    fn brand(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let family = theme.typography.brand_family.clone();
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(sb::LOGO_ROW_GAP))
            .child(FishLogo::new(sb::BRAND_MARK))
            .child(
                truncated(cx.t(ns::COMMON, "brand.localBuild"))
                    .h(px(sb::BRAND_NAME_LINE_HEIGHT))
                    .font_family(family)
                    .text_size(px(sb::BRAND_NAME_SIZE))
                    .line_height(px(sb::BRAND_NAME_LINE_HEIGHT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.alias_label_primary),
            )
    }

    fn panel_navigation(&self, wide: bool, window: &mut Window, cx: &App) -> Div {
        let p = cx.theme().palette;
        let mut list = div().flex().flex_col().gap(px(2.0)).mb(px(6.0));
        if !wide {
            list = list.items_center();
        }
        let pinned_panel_count = self
            .sidebar_state
            .visible_pinned_panels(&self.sidebar_panels)
            .len();
        for panel in self
            .sidebar_state
            .visible_pinned_panels(&self.sidebar_panels)
        {
            let active = self.sidebar_state.active_panel_id.as_deref() == Some(panel.id.as_str());
            let dispatch = self.sidebar_dispatch.clone();
            let id = panel.id.clone();
            let glyph = panel.icon_glyph;
            let label = panel.label.clone();
            let unpin_id = panel.id.clone();
            let unpin_dispatch = self.sidebar_dispatch.clone();
            let more_focus = self.sidebar_more_focus.anchor.clone();
            let mut row = div()
                .id(SharedString::from(format!("sidebar-panel-{}", panel.id)))
                .group("sidebar-panel-row")
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(radius::MD))
                .cursor_pointer()
                .when(active, |d| d.bg(p.alias_interactive_bg_hover))
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    dispatch(SidebarAction::SelectPanel(id.clone()), window, cx);
                })
                .child(
                    icon(glyph)
                        .size(if wide { 16.0 } else { 18.0 })
                        .color(if active {
                            p.alias_label_primary
                        } else {
                            p.alias_label_secondary
                        }),
                );
            if wide && panel.id != sidebar_shell::FIXED_PANEL_ID {
                row = row.child(
                    div()
                        .id(SharedString::from(format!(
                            "sidebar-panel-unpin-{}",
                            panel.id
                        )))
                        .absolute()
                        .right(px(6.0))
                        .top(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(22.0))
                        .rounded(px(radius::XS))
                        .opacity(0.0)
                        .group_hover("sidebar-panel-row", |style| style.opacity(1.0))
                        .hover(move |style| style.bg(p.alias_interactive_bg_active))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            window.focus(&more_focus);
                            unpin_dispatch(
                                SidebarAction::SetPinned {
                                    id: unpin_id.clone(),
                                    pinned: false,
                                },
                                window,
                                cx,
                            );
                        })
                        .child(icon("pin-fill").size(14.0).color(p.alias_label_tertiary)),
                );
            }
            if wide {
                list = list.child(
                    row.h(px(34.0))
                        .px(px(sb::ROW_PADDING - sb::PAINT_INSET))
                        .justify_start()
                        .gap(px(sb::LABEL_GAP))
                        .child(truncated(label).text_size(px(sb::FONT_SIZE)).text_color(
                            if active {
                                p.alias_label_primary
                            } else {
                                p.alias_label_secondary
                            },
                        )),
                );
            } else {
                list = list.child(row.size(px(sb::RAIL_BUTTON)));
            }
        }
        if self.sidebar_state.has_entry_actions {
            let dispatch = self.sidebar_dispatch.clone();
            let more = div()
                .id(if wide {
                    "sidebar-more"
                } else {
                    "sidebar-rail-more"
                })
                .track_focus(&self.sidebar_more_focus.anchor)
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(radius::MD))
                .cursor_pointer()
                .when(self.sidebar_state.more_open, |d| {
                    d.bg(p.alias_interactive_bg_hover)
                })
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    dispatch(SidebarAction::ToggleMoreMenu, window, cx);
                })
                .child(
                    icon("apps-add-outline")
                        .size(if wide { 16.0 } else { 18.0 })
                        .color(p.alias_label_secondary),
                );
            list = list.child(if wide {
                more.h(px(34.0))
                    .px(px(sb::ROW_PADDING - sb::PAINT_INSET))
                    .justify_start()
                    .gap(px(sb::LABEL_GAP))
                    .child(
                        truncated(sidebar_shell::t(cx.global::<Catalog>().locale(), "more"))
                            .text_size(px(sb::FONT_SIZE))
                            .text_color(p.alias_label_secondary),
                    )
            } else {
                more.size(px(sb::RAIL_BUTTON))
            });
            if self.sidebar_state.more_open {
                let entries: Vec<SidebarMenuEntry<'_>> = self
                    .sidebar_panels
                    .iter()
                    .filter(|panel| panel.id != sidebar_shell::FIXED_PANEL_ID)
                    .map(|panel| SidebarMenuEntry {
                        id: panel.id.as_str(),
                        label: panel.label.as_str(),
                        pinned: self.sidebar_state.pins.is_pinned(&panel.id),
                        active: self
                            .sidebar_state
                            .active_panel_id
                            .as_ref()
                            .is_some_and(|active| active == &panel.id),
                    })
                    .collect();
                let entry_focus = self.sidebar_more_focus.entries.clone();
                let focus_lookup = move |id: &str| {
                    entry_focus
                        .get(id)
                        .expect("sidebar More menu entry focus handle")
                        .clone()
                };
                let focus_handles = EntryMenuFocusHandles {
                    entries: &focus_lookup,
                    browse: self.sidebar_more_focus.browse.clone(),
                    create: self.sidebar_more_focus.create.clone(),
                };
                let menu_dispatch = self.sidebar_dispatch.clone();
                let menu_action: entry_customization::MenuAction =
                    Rc::new(move |_, action, window, cx| {
                        // EntryMenuContent's contract is dismiss-before-act for
                        // every row, including pin and footer actions.
                        menu_dispatch(SidebarAction::DismissMoreMenu, window, cx);
                        match action {
                            entry_customization::Action::Open(id) => menu_dispatch(
                                SidebarAction::SelectPanelMore(id.to_owned()),
                                window,
                                cx,
                            ),
                            entry_customization::Action::Pin(id) => menu_dispatch(
                                SidebarAction::SetPinned {
                                    id: id.to_owned(),
                                    pinned: true,
                                },
                                window,
                                cx,
                            ),
                            entry_customization::Action::Browse => {
                                menu_dispatch(SidebarAction::BrowsePlugins, window, cx)
                            }
                            entry_customization::Action::Create => {
                                menu_dispatch(SidebarAction::CreatePlugin, window, cx)
                            }
                        }
                    });
                let panel_icons: HashMap<String, &'static str> = self
                    .sidebar_panels
                    .iter()
                    .map(|panel| (panel.id.clone(), panel.icon_glyph))
                    .collect();
                let entry_icon = move |request: EntryIconRequest<'_>| {
                    let panel_icon = panel_icons
                        .get(request.id)
                        .copied()
                        .unwrap_or("personalization-outline");
                    icon(panel_icon)
                        .size(f32::from(request.size))
                        .color(if request.active {
                            p.alias_brand_primary
                        } else {
                            p.alias_label_secondary
                        })
                        .into_any_element()
                };
                let content = entry_customization::menu_content_with_focus(
                    EntryRegion::Sidebar,
                    &entries,
                    self.sidebar_panels
                        .iter()
                        .any(|panel| panel.id == sidebar_shell::FIXED_PANEL_ID),
                    cx.global::<Catalog>().locale(),
                    &entry_icon,
                    menu_action,
                    true,
                    &focus_handles,
                    window,
                    cx,
                );

                let mut focus_walk: Vec<(FocusHandle, SidebarAction)> = Vec::new();
                for entry in entries.iter().filter(|entry| !entry.pinned) {
                    if let Some(handles) = self.sidebar_more_focus.entries.get(entry.id) {
                        focus_walk.push((
                            handles.row.clone(),
                            SidebarAction::SelectPanelMore(entry.id.to_owned()),
                        ));
                        focus_walk.push((
                            handles.pin.clone(),
                            SidebarAction::SetPinned {
                                id: entry.id.to_owned(),
                                pinned: true,
                            },
                        ));
                    }
                }
                if self
                    .sidebar_panels
                    .iter()
                    .any(|panel| panel.id == sidebar_shell::FIXED_PANEL_ID)
                {
                    focus_walk.push((
                        self.sidebar_more_focus.browse.clone(),
                        SidebarAction::BrowsePlugins,
                    ));
                }
                focus_walk.push((
                    self.sidebar_more_focus.create.clone(),
                    SidebarAction::CreatePlugin,
                ));
                if !focus_walk.iter().any(|(focus, _)| focus.is_focused(window))
                    && let Some((focus, _)) = focus_walk.first()
                {
                    window.focus(focus);
                }

                let menu_max_width = (f32::from(window.viewport_size().width) - 24.0).max(0.0);
                let outside_dispatch = self.sidebar_dispatch.clone();
                let key_dispatch = self.sidebar_dispatch.clone();
                let anchor_focus = self.sidebar_more_focus.anchor.clone();
                let key_anchor_focus = anchor_focus.clone();
                let mut panel = div()
                    .id("sidebar-more-menu")
                    .flex()
                    .flex_col()
                    .w(px(288.0))
                    .max_w(px(menu_max_width))
                    .gap(px(2.0))
                    .p(px(4.0))
                    .rounded(px(radius::MD))
                    .bg(p.alias_bg_layer_2)
                    .border(px(0.5))
                    .border_color(p.alias_border_l2)
                    .on_mouse_down_out(move |_, window, cx| {
                        outside_dispatch(SidebarAction::DismissMoreMenu, window, cx);
                    })
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        let key = event.keystroke.key.as_str();
                        if key == "escape" || (key == "tab" && event.keystroke.modifiers.shift) {
                            cx.stop_propagation();
                            key_dispatch(SidebarAction::DismissMoreMenu, window, cx);
                            window.focus(&key_anchor_focus);
                            return;
                        }
                        let focused = focus_walk
                            .iter()
                            .position(|(focus, _)| focus.is_focused(window));
                        if matches!(key, "down" | "up" | "home" | "end") {
                            cx.stop_propagation();
                            let next = match key {
                                "home" => 0,
                                "end" => focus_walk.len().saturating_sub(1),
                                "down" => focused.map_or(0, |index| (index + 1) % focus_walk.len()),
                                _ => focused.map_or(0, |index| {
                                    if index == 0 {
                                        focus_walk.len() - 1
                                    } else {
                                        index - 1
                                    }
                                }),
                            };
                            if let Some((focus, _)) = focus_walk.get(next) {
                                window.focus(focus);
                            }
                            return;
                        }
                        if key == "tab" {
                            cx.stop_propagation();
                            if let Some((_, action)) =
                                focused.and_then(|index| focus_walk.get(index))
                            {
                                key_dispatch(SidebarAction::DismissMoreMenu, window, cx);
                                key_dispatch(action.clone(), window, cx);
                            } else if let Some((focus, _)) = focus_walk.first() {
                                window.focus(focus);
                            }
                        }
                    })
                    .child(content);
                let menu_x = if wide {
                    self.sidebar_state.width + 8.0
                } else {
                    layout::SIDEBAR_RAIL + 8.0
                };
                let row_height = if wide { 36.0 } else { 38.0 };
                let menu_y =
                    if wide { 126.0 } else { 88.0 } + pinned_panel_count as f32 * row_height;
                list = list.child(deferred(
                    anchored()
                        .position(point(px(menu_x), px(menu_y)))
                        .snap_to_window_with_margin(px(12.0))
                        .child(panel),
                ));
            }
        }
        list
    }

    fn settings_trigger(&self, wide: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let locale = cx.global::<Catalog>().locale();
        let settings_open = self.settings_state.open;
        let shortcut = Some(SharedString::from(
            if cx.theme().platform == Platform::MacOs {
                "⌘,"
            } else {
                "Ctrl+,"
            },
        ));
        self.notice_stack.update(cx, |stack, cx| {
            stack.presentation(locale, wide, false, cx);
        });
        let launcher = self.account_ui.update(cx, |ui, cx| {
            ui.set_shell(locale, wide, shortcut, false, cx);
            ui.set_settings_open(settings_open, cx);
            ui.render_menu(window, cx)
        });
        let notices = self.account_ui.read(cx).render_notices();
        let p = cx.theme().palette;
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .when(wide, |d| d.w_full().my(px(4.0)))
            .when(!wide, |d| {
                d.w(px(settings_shell::TRIGGER_SIZE_RAIL))
                    .mt(px(8.0))
                    .mb(px(10.0))
            })
            .child(launcher);
        if wide {
            if let Some(conn) = self.connection_indicator {
                let (label, color) = match conn {
                    settings_shell::ConnectionIndicatorState::Connecting => (
                        settings_shell::copy(locale, "connection.connecting"),
                        p.alias_label_secondary,
                    ),
                    settings_shell::ConnectionIndicatorState::Disconnected => (
                        settings_shell::copy(locale, "connection.error"),
                        p.alias_state_error_primary,
                    ),
                    settings_shell::ConnectionIndicatorState::Recovered => (
                        settings_shell::copy(locale, "connection.connected"),
                        p.alias_brand_primary,
                    ),
                };
                let pill = div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(radius::PILL))
                    .bg(p.alias_interactive_bg_hover)
                    .text_size(px(12.0))
                    .text_color(color)
                    .child(label);
                if conn == settings_shell::ConnectionIndicatorState::Disconnected {
                    let dispatch = self.settings_dispatch.clone();
                    let key = self.settings_dispatch.clone();
                    row = row.child(
                        pill.id("settings-reconnect")
                            .focusable()
                            .tab_index(0)
                            .focus_ring(cx)
                            .cursor_pointer()
                            .on_click(move |_, window, cx| {
                                dispatch(settings_shell::Gesture::Reconnect, window, cx)
                            })
                            .on_key_down(move |event, window, cx| {
                                if !event.is_held
                                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                                {
                                    cx.stop_propagation();
                                    key(settings_shell::Gesture::Reconnect, window, cx);
                                }
                            }),
                    );
                } else {
                    row = row.child(pill);
                }
            } else if let Some(pres) = &self.settings_desktop_update.presentation
                && matches!(
                    pres.phase,
                    settings_shell::types::DesktopUpdatePhase::Available
                        | settings_shell::types::DesktopUpdatePhase::Downloading
                        | settings_shell::types::DesktopUpdatePhase::Ready
                        | settings_shell::types::DesktopUpdatePhase::Installing
                )
            {
                let dispatch = self.settings_dispatch.clone();
                let key = self.settings_dispatch.clone();
                row = row.child(
                    div()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(radius::PILL))
                        .bg(p.alias_brand_primary)
                        .text_size(px(12.0))
                        .text_color(p.alias_label_on_color)
                        .child(pres.version.clone().unwrap_or_else(|| "Update".into()))
                        .id("settings-desktop-update")
                        .focusable()
                        .tab_index(0)
                        .focus_ring(cx)
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            dispatch(settings_shell::Gesture::OpenDesktopUpdate, window, cx)
                        })
                        .on_key_down(move |event, window, cx| {
                            if !event.is_held
                                && matches!(event.keystroke.key.as_str(), "enter" | "space")
                            {
                                cx.stop_propagation();
                                key(settings_shell::Gesture::OpenDesktopUpdate, window, cx);
                            }
                        }),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .when(wide, |column| column.child(notices))
            .child(row)
    fn settings_trigger(&self, wide: bool, cx: &App) -> Div {
        settings_shell::render_trigger(
            wide,
            self.settings_state.open,
            self.connection_indicator,
            &self.settings_desktop_update,
            &self.settings_trigger_focus,
            cx.global::<Catalog>().locale(),
            &self.settings_dispatch,
            cx,
        )
    }

    fn sidebar(
        &self,
        width: f32,
        drawer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let platform = theme.platform;
        let wide = self.sidebar_open;
        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .h_full()
            .w(px(width))
            .overflow_hidden();
        root = if platform.has_vibrancy() && !drawer {
            root.bg(p.specific_sidebar_tint)
                .child(div().absolute().inset_0().bg(linear_gradient(
                    180.0,
                    linear_color_stop(p.specific_sidebar_wash_top, 0.0),
                    linear_color_stop(p.specific_sidebar_wash_bottom, 1.0),
                )))
        } else {
            root.bg(p.specific_sidebar_fill)
        };
        if !drawer && !platform.has_vibrancy() {
            root = root.border_r(px(0.5)).border_color(p.alias_border_l1);
        }
        let navigation = cx.t(ns::SIDEBAR, "navigation.label");
        let workspace_notice = self.workspace_notice.clone().map(|message| {
            div()
                .mx(px(sb::ROW_PADDING - sb::PAINT_INSET))
                .mb(px(6.0))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(radius::SM))
                .bg(p.specific_input_major)
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(p.alias_state_warn_label)
                .child(truncated(SharedString::from(message)))
        });
        let content = if wide {
            let mut column = div()
                .relative()
                .flex()
                .flex_col()
                .size_full()
                .py(px(sb::BLOCK_PADDING))
                .px(px(sb::INLINE_PADDING))
                .text_size(px(sb::FONT_SIZE))
                .text_color(p.alias_label_primary);
            if platform == Platform::MacOs {
                column = column.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_end()
                        .h(px(sb::TOP_STRIP_HEIGHT))
                        .mt(px(-sb::BLOCK_PADDING))
                        .mx(px(-sb::INLINE_PADDING))
                        .px(px(sb::INLINE_PADDING + sb::PAINT_INSET))
                        .window_drag_region()
                        .child(self.sidebar_toggle(true, cx)),
                );
            }
            let mut logo_row = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .gap(px(sb::LOGO_ROW_GAP))
                .h(px(sb::LOGO_ROW_HEIGHT))
                .pt(px(8.0))
                .pb(px(8.0))
                .pl(px(8.0))
                .window_drag_region()
                .child(self.brand(cx));
            if platform == Platform::MacOs {
                logo_row = logo_row.mt(px(-sb::TOP_STRIP_LOGO_OVERLAP));
            } else {
                logo_row = logo_row.child(self.sidebar_toggle(true, cx));
            }
            column
                .child(logo_row)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(sb::LABEL_GAP))
                        .mx(px(sb::PAINT_INSET + 1.0))
                        .mb(px(6.0))
                        .child(self.new_session_button(true, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .px(px(sb::PAINT_INSET))
                        .child(self.panel_navigation(true, window, cx))
                        .child(
                            div()
                                .px(px(sb::ROW_PADDING - sb::PAINT_INSET))
                                .pt(px(12.0))
                                .text_size(px(12.0))
                                .line_height(px(20.0))
                                .text_color(p.alias_label_tertiary)
                                .child(truncated(navigation)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .when_some(workspace_notice, |column, notice| column.child(notice))
                                .child(self.workspace_browser.clone()),
                        ),
                )
                .child(self.settings_trigger(true, window, cx))
        } else {
            div()
                .flex()
                .flex_col()
                .items_center()
                .size_full()
                .gap(px(sb::RAIL_GAP))
                .pt(px(sb::RAIL_PADDING_TOP
                    + if platform == Platform::MacOs {
                        sb::TOP_STRIP_HEIGHT - sb::RAIL_PADDING_TOP
                    } else {
                        0.0
                    }))
                .px(px(sb::RAIL_PADDING_X))
                .pb(px(sb::RAIL_PADDING_BOTTOM))
                .window_drag_region()
                .child(self.sidebar_toggle(false, cx))
                .child(self.new_session_button(false, cx))
                .child(self.panel_navigation(false, window, cx))
                .child(div().flex_1())
                .child(self.settings_trigger(false, window, cx))
        };
        root.child(content)
    }

    fn terminal_sidebar(
        &mut self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let title = terminal_copy(cx, "title", &[]);
        let new_label = terminal_copy(cx, "new", &[]);
        let body_height = (height - 118.0).max(80.0);
        let terminal_size = self.theme_snapshot.font_sizes.get(FontRole::Terminal) as f32;
        let terminal_scale = terminal_size / 13.0;
        let terminal_cell_width = 7.8 * terminal_scale;
        let terminal_line_height = 18.0 * terminal_scale;
        let terminal_family = Self::configured_family(
            self.theme_snapshot.font_families.get(FontRole::Terminal),
            "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
        );
        let active = self.active_terminal().map(|(key, view)| {
            let session = self.terminal_sidebar.session_id.clone();
            let host_state = view.state.get_snapshot();
            let cache_key = (session.clone(), key.clone());
            let scroll = self
                .terminal_scrolls
                .entry((session, key.clone()))
                .or_insert_with(ScrollHandle::new)
                .clone();
            let scroll_top = -f32::from(scroll.offset().y);
            let scroll_bottom = f32::from(scroll.max_offset().height);
            let presentation = self.terminal_presentations.entry(cache_key).or_default();
            presentation.mount(&view);
            presentation.observe_scroll(scroll_top, scroll_bottom);
            presentation.apply_render(view.as_ref(), &host_state);
            let projected = presentation.view_state(&host_state);
            if projected.writable
                && let Some((cols, rows)) = fit_grid(
                    width - 18.0,
                    body_height,
                    terminal_cell_width,
                    terminal_line_height,
                    projected.max_cols,
                    projected.max_rows,
                )
                && (projected.cols != cols || projected.rows != rows)
                && presentation.resize_pending() != Some((cols as usize, rows as usize))
            {
                presentation.resize_host(cols as usize, rows as usize);
                view.resize(cols as usize, rows as usize);
            }
            let projected = presentation.view_state(&host_state);
            let cursor = (
                projected.styled_screen.cursor_row,
                projected.styled_screen.cursor_col,
                projected.styled_screen.cursor_hidden,
            );
            let follow = presentation.follows_scroll_bottom();
            (key, view, projected, cursor, scroll, follow)
        });
        if let Some((_, _, _, _, scroll, true)) = active.as_ref() {
            scroll.scroll_to_bottom();
        }

        let mut strip = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(34.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l1)
            .overflow_hidden();
        for tab in self.terminal_sidebar.layout.primary.tabs.clone() {
            let key = occurrence_key(&tab);
            let active_key =
                self.terminal_sidebar.layout.primary.active.as_deref() == Some(key.as_str());
            let view_key = (self.terminal_sidebar.session_id.clone(), key.clone());
            let host_info = self
                .terminal_views
                .get(&view_key)
                .and_then(|view| view.state.get_snapshot().info);
            let terminal_title = host_info
                .as_ref()
                .map(|info| info.title.clone())
                .or(tab.title.clone())
                .unwrap_or_else(|| title.to_string());
            let agent_controlled = host_info.as_ref().is_some_and(|info| {
                info.origin == HostTerminalParty::Agent && info.control == HostTerminalParty::Agent
            });
            let sandbox_badge = !agent_controlled
                && host_info.as_ref().is_some_and(|info| {
                    matches!(
                        info.sandbox_mode,
                        Some(HostSandboxMode::ReadOnly | HostSandboxMode::WorkspaceWrite)
                    )
                });
            let select_key = key.clone();
            let close_key = key.clone();
            strip = strip.child(
                div()
                    .id(SharedString::from(format!("terminal-tab-{key}")))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .h_full()
                    .pl(px(9.0))
                    .pr(px(4.0))
                    .max_w(px(170.0))
                    .cursor_pointer()
                    .border_r(px(0.5))
                    .border_color(p.alias_border_l1)
                    .bg(if active_key {
                        p.alias_bg_base
                    } else {
                        p.alias_bg_layer_1
                    })
                    .text_color(if active_key {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_terminal_tab(&select_key);
                        window.focus(&this.terminal_focus);
                        cx.notify();
                    }))
                    .child(icon("code-outline").size(12.0))
                    .when(agent_controlled, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .px(px(3.0))
                                .rounded(px(3.0))
                                .text_size(px(9.0))
                                .bg(p.alias_state_business_tertiary)
                                .text_color(p.alias_state_business_primary)
                                .child(terminal_copy(cx, "badge.agent", &[])),
                        )
                    })
                    .when(sandbox_badge, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .px(px(3.0))
                                .rounded(px(3.0))
                                .text_size(px(9.0))
                                .bg(p.alias_state_warn_tertiary)
                                .text_color(p.alias_state_warn_primary)
                                .child(terminal_copy(cx, "badge.sandbox", &[])),
                        )
                    })
                    .child(truncated(terminal_title))
                    .child(
                        div()
                            .id(SharedString::from(format!("terminal-close-{close_key}")))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(18.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(move |style| style.bg(p.alias_button_tool_bar_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_terminal_tab(&close_key);
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .child(icon("close-outline").size(10.0)),
                    ),
            );
        }
        strip = strip.child(
            div()
                .id("terminal-new-tab")
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.0))
                .ml(px(3.0))
                .rounded(px(radius::MD))
                .cursor_pointer()
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .tooltip({
                    let label = new_label.clone();
                    move |_, cx| cx.new(|_| Tooltip(label.clone())).into()
                })
                .on_click(cx.listener(|this, _, window, cx| this.open_terminal(None, window, cx)))
                .child(icon("plus-outline").size(15.0).color(p.alias_label_primary)),
        );

        let mut body = div().flex().flex_col().flex_1().min_h_0();
        if let Some((
            _key,
            view,
            state,
            (cursor_row, cursor_col, cursor_hidden),
            terminal_scroll,
            _,
        )) = active
        {
            let status = terminal_status(&state);
            let ended = matches!(
                status,
                Some(TerminalStatus::Exited(_)) | Some(TerminalStatus::Closed)
            );
            let retry = !ended
                && matches!(
                    state.phase,
                    TerminalPhase::Failed | TerminalPhase::Disconnected
                );
            let readonly = state.phase == TerminalPhase::Connected
                && state.process_state == Some(TerminalProcessState::Running)
                && !state.writable;
            if status.is_some() || retry || readonly {
                let mut row = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .min_h(px(28.0))
                    .px(px(10.0))
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary);
                if let Some(status) = status {
                    let code = state
                        .exit_code
                        .map_or_else(|| "—".into(), |code| code.to_string());
                    let text = if matches!(status, TerminalStatus::Exited(_)) {
                        terminal_copy(cx, status_locale_key(&status), &[("code", &code)])
                    } else {
                        terminal_copy(cx, status_locale_key(&status), &[])
                    };
                    row = row.child(text);
                }
                if readonly {
                    let control_view = view.clone();
                    row = row.child(terminal_copy(cx, "readonly", &[])).child(
                        div()
                            .id("terminal-take-control")
                            .px(px(8.0))
                            .h(px(22.0))
                            .flex()
                            .items_center()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .bg(p.alias_button_tool_bar_fill)
                            .text_color(p.alias_label_primary)
                            .hover(move |style| style.bg(p.alias_button_tool_bar_hover))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                control_view.connect();
                                cx.notify();
                            }))
                            .child(terminal_copy(cx, "control", &[])),
                    );
                }
                if retry {
                    let reconnect_view = view.clone();
                    let refresh_view = view.clone();
                    let runtime = self.runtime_handle.clone();
                    let has_info = state.process_state.is_some();
                    row = row.child(
                        div()
                            .id("terminal-reconnect")
                            .px(px(8.0))
                            .h(px(22.0))
                            .flex()
                            .items_center()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .bg(p.alias_button_tool_bar_fill)
                            .text_color(p.alias_label_primary)
                            .hover(move |style| style.bg(p.alias_button_tool_bar_hover))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                if has_info {
                                    reconnect_view.connect();
                                } else {
                                    let refresh_view = refresh_view.clone();
                                    runtime.spawn(async move {
                                        let _ = refresh_view.refresh().await;
                                    });
                                }
                                cx.notify();
                            }))
                            .child(terminal_copy(
                                cx,
                                if state.phase == TerminalPhase::Disconnected {
                                    "reconnect"
                                } else {
                                    "retry"
                                },
                                &[],
                            )),
                    );
                }
                if ended {
                    row = row.child(
                        div()
                            .id("terminal-new-ended")
                            .px(px(8.0))
                            .h(px(22.0))
                            .flex()
                            .items_center()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .bg(p.alias_button_tool_bar_fill)
                            .text_color(p.alias_label_primary)
                            .hover(move |style| style.bg(p.alias_button_tool_bar_hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_terminal(None, window, cx)
                            }))
                            .child(new_label.clone()),
                    );
                }
                body = body.child(row);
            }
            const ROW_HEIGHT: f32 = 18.0;
            const OVERSCAN_ROWS: usize = 4;
            let rows = terminal_visible_rows(&state.styled_screen);
            let row_count = rows.len();
            let total_rows = row_count.max(1);
            let scroll_top = (-f32::from(terminal_scroll.offset().y)).max(0.0);
            let viewport_height = f32::from(terminal_scroll.bounds().size.height).max(ROW_HEIGHT);
            let first = ((scroll_top / ROW_HEIGHT).floor() as usize).saturating_sub(OVERSCAN_ROWS);
            let last = (((scroll_top + viewport_height) / ROW_HEIGHT).ceil() as usize)
                .saturating_add(OVERSCAN_ROWS + 1)
                .min(row_count);
            let first = first.min(last);
            let trailing_rows = total_rows.saturating_sub(last);
            let focused = self.terminal_focus.is_focused(window);
            let (cursor_fill, _) =
                terminal_cursor_colors(&state.theme, p.alias_label_primary, p.alias_bg_layer_1);
            let mut screen_rows = div()
                .relative()
                .flex()
                .flex_col()
                .min_w_0()
                .h(px(total_rows as f32 * ROW_HEIGHT))
                .child(div().flex_none().h(px(first as f32 * ROW_HEIGHT)))
                .children(rows[first..last].iter().map(|row| {
                    div()
                        .h(px(ROW_HEIGHT))
                        .whitespace_nowrap()
                        .child(terminal_row_styled_text(
                            row,
                            &state.theme,
                            p.alias_label_primary,
                            p.alias_bg_layer_1,
                        ))
                        .into_any_element()
                }))
                .child(div().flex_none().h(px(trailing_rows as f32 * ROW_HEIGHT)));
            if focused
                && state.process_state == Some(TerminalProcessState::Running)
                && !cursor_hidden
            {
                screen_rows = screen_rows.child(
                    div()
                        .absolute()
                        .left(px(cursor_col as f32 * 7.8))
                        .top(px(cursor_row as f32 * ROW_HEIGHT))
                        .w(px(8.0))
                        .h(px(ROW_HEIGHT - 1.0))
                        .rounded(px(1.0))
                        .bg(cursor_fill)
                        .opacity(0.75),
                );
            }
            body = body.child(
                div()
                    .id("terminal-screen")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .m(px(4.0))
                    .p(px(8.0))
                    .rounded(px(4.0))
                    .bg(p.alias_bg_layer_1)
                    .text_color(if focused {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    })
                    .font_family(terminal_family.clone())
                    .text_size(px(terminal_size))
                    .line_height(px(terminal_line_height))
                    .track_focus(&self.terminal_focus)
                    .focus_ring(cx)
                    .on_key_down(cx.listener(Self::terminal_key))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.terminal_focus);
                            cx.notify();
                        }),
                    )
                    .relative()
                    .when(
                        focused
                            && state.process_state == Some(TerminalProcessState::Running)
                            && !cursor_hidden,
                        |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .left(px(8.0 + f32::from(cursor_col) * terminal_cell_width))
                                    .top(px(8.0 + f32::from(cursor_row) * terminal_line_height))
                                    .w(px(terminal_cell_width.max(4.0)))
                                    .h(px((terminal_line_height - 1.0).max(4.0)))
                                    .rounded(px(1.0))
                                    .bg(p.alias_state_business_primary)
                                    .opacity(0.75),
                            )
                        },
                    )
                    .child(scroll_area(
                        "terminal-scroll",
                        &terminal_scroll,
                        Elevation::L1,
                        screen_rows,
                        cx,
                    )),
            );
            let issue_error = state
                .issue
                .map(|issue| terminal_copy(cx, issue.locale_key(), &[]).to_string());
            if let Some(error) = issue_error.or(state.error).or(self.terminal_error.clone()) {
                body = body.child(
                    div()
                        .flex_none()
                        .px(px(10.0))
                        .py(px(5.0))
                        .text_size(px(12.0))
                        .text_color(p.alias_state_error_primary)
                        .child(terminal_copy(cx, "failed", &[("message", &error)])),
                );
            }
        } else {
            let mut guide = div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(12.0))
                .px(px(18.0))
                .child(
                    icon("code-outline")
                        .size(34.0)
                        .color(p.alias_label_secondary),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child(title.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_secondary)
                        .child(terminal_copy(cx, "description", &[])),
                );
            if self.terminal_shells.is_empty() {
                guide = guide.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_state_error_primary)
                        .child(terminal_copy(cx, "shellEmpty", &[])),
                );
            } else {
                guide = guide.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(px(6.0))
                        .children(self.terminal_shells.clone().into_iter().map(|shell| {
                            let path = shell.path.clone();
                            div()
                                .id(SharedString::from(format!("terminal-shell-{}", shell.name)))
                                .h(px(26.0))
                                .px(px(9.0))
                                .flex()
                                .items_center()
                                .rounded(px(radius::MD))
                                .cursor_pointer()
                                .bg(p.alias_button_tool_bar_fill)
                                .hover(move |style| style.bg(p.alias_button_tool_bar_hover))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.terminal_selected_shell = Some(path.clone());
                                    this.open_terminal(Some(path.clone()), window, cx);
                                }))
                                .child(shell.name)
                        })),
                );
            }
            if let Some(error) = &self.terminal_error {
                guide = guide.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_state_error_primary)
                        .child(terminal_copy(cx, "failed", &[("message", error)])),
                );
            }
            body = body.child(guide);
        }

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .h_full()
            .bg(p.alias_bg_layer_1)
            .border_l(px(0.5))
            .border_color(p.alias_border_l1)
            .text_color(p.alias_label_primary)
            .text_size(px(13.0))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .h(px(38.0))
                    .px(px(10.0))
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l1)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(icon("code-outline").size(15.0))
                            .child(title)
                            .when(!self.terminal_shells.is_empty(), |this| {
                                let selected = self
                                    .terminal_selected_shell
                                    .clone()
                                    .or_else(|| {
                                        self.terminal_shells.first().map(|shell| shell.path.clone())
                                    })
                                    .and_then(|path| {
                                        self.terminal_shells
                                            .iter()
                                            .find(|shell| shell.path == path)
                                            .map(|shell| shell.name.clone())
                                    })
                                    .unwrap_or_default();
                                this.child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.alias_label_tertiary)
                                        .child(selected),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("terminal-sidebar-collapse")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.0))
                            .rounded(px(radius::MD))
                            .cursor_pointer()
                            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_terminal(&ToggleTerminal, window, cx)
                            }))
                            .child(icon("panel-left-outline").size(15.0)),
                    ),
            )
            .child(strip)
            .child(body)
    }

    fn cycle_locale(&mut self, cx: &mut Context<Self>) {
        let current = cx.global::<Catalog>().locale();
        let index = Locale::ALL.iter().position(|l| *l == current).unwrap_or(0);
        let next = Locale::ALL[(index + 1) % Locale::ALL.len()];
        cx.update_global::<Catalog, _>(|catalog, _| catalog.set_locale(next));
        let lifecycle = self.notification_client.lifecycle.clone();
        cx.spawn(async move |_, _| locale_changed(&lifecycle, next.code()).await)
            .detach();
        self.persist_setting("locale", "preference", json!(next.code()));
        cx.notify();
    }

    fn cycle_appearance(&mut self, cx: &mut Context<Self>) {
        let preference = cx.theme().preference.next();
        cx.update_global::<Theme, _>(|theme, _| {
            theme.set_preference(preference);
        });
        let stored = match preference {
            dsh_ui_prelude::ThemePreference::System => "system",
            dsh_ui_prelude::ThemePreference::Light => "light",
            dsh_ui_prelude::ThemePreference::Dark => "dark",
        };
        self.persist_setting("ui-theme", "preference", json!(stored));
        cx.notify();
    }

    fn settings_rows(&self, cx: &App) -> Rc<Vec<SettingsSectionRow>> {
        self.settings_sections.rows(cx.global::<Catalog>().locale())
    fn drain_remote_connection_clipboard(&mut self, cx: &mut Context<Self>) {
        while let Ok((text, done)) = self.remote_connection_clipboard_receiver.try_recv() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            let _ = done.send(true);
        }
    }

    fn ensure_remote_connection_probe(&mut self, cx: &mut Context<Self>) {
        self.drain_remote_connection_clipboard(cx);
        if self.remote_connection_available || self.remote_connection_probe_started {
            return;
        }
        self.remote_connection_probe_started = true;
        let bridge = self.host_bridge.clone();
        cx.spawn(async move |entity, cx| {
            let result = remote_connection_call_raw(
                &bridge,
                "remoteConnection/status",
                json!({ "id": null }),
            )
            .await;
            let _ = entity.update(cx, |this, cx| {
                this.finish_remote_connection_probe(result, cx);
            });
        })
        .detach();
    }

    fn finish_remote_connection_probe(
        &mut self,
        result: Result<Value, HostRpcError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(_) => {
                self.remote_connection_available = true;
                self.create_remote_connection_composition();
            }
            Err(error) if remote_connection_method_missing(&error) => {
                self.remote_connection_available = false;
            }
            Err(error)
                if !error.code.starts_with("gateway/") && !error.code.starts_with("transport/") =>
            {
                // A feature business error still proves that the composed endpoint exists.
                self.remote_connection_available = true;
                self.create_remote_connection_composition();
            }
            Err(_) => {
                // Host startup/transport failure is not evidence of absence; retry on next open.
                self.remote_connection_probe_started = false;
            }
        }
        cx.notify();
    }

    fn create_remote_connection_composition(&mut self) {
        if self.remote_connection.is_some() {
            return;
        }
        let remote = NativeRemoteConnectionRemote::new(self.host_bridge.clone());
        let remotes = remote_connection::RemoteConnectionRemotes {
            connection: remote.clone(),
            login_link: remote.clone(),
            pairing_decisions: remote.clone(),
            pairing_requests: remote,
        };
        let clipboard = NativeClipboardWriter::new(self.remote_connection_clipboard_sender.clone());
        // Native GPUI owns the browser-feature face here; true enables the oracle's
        // login-address invalidation wiring while browser-only slot registration remains absent.
        let composition = RemoteConnectionComposition::new(remotes, clipboard, true);
        composition.activate_pairing_approval();
        let mut unsubscribe: Vec<Box<dyn Fn() + Send + Sync>> = Vec::new();
        macro_rules! observe_remote_store {
            ($store:expr) => {{
                let store = ($store).clone();
                let events = Arc::new(std::sync::Mutex::new(self.host_events.clone()));
                unsubscribe.push(store.subscribe(Box::new(move || {
                    if let Ok(events) = events.lock() {
                        let _ = events.send(HostEvent {
                            method: "remoteConnection/changed",
                            result: Ok(json!(true)),
                        });
                    }
                })));
            }};
        }
        observe_remote_store!(composition.connection.store);
        observe_remote_store!(composition.login_link.store);
        observe_remote_store!(composition.approval.state);
        self._remote_connection_unsubscribers = unsubscribe;
        self.remote_connection = Some(composition);
    }

    fn activate_remote_connection_settings(&mut self, cx: &mut Context<Self>) {
        self.ensure_remote_connection_probe(cx);
        let Some(composition) = self.remote_connection.clone() else {
            return;
        };
        composition.activate_pairing_approval();
        let initial = {
            let state = composition.connection.store.get_snapshot();
            state.deployment.is_none() && state.phase == RemoteConnectionPhase::Loading
        };
        if initial {
            let connection = composition.connection.clone();
            self.runtime_handle
                .spawn(async move { connection.load().await });
        }
        let inactive = self
            .remote_connection_pairing_task
            .as_ref()
            .map(|task| task.is_finished())
            .unwrap_or(true);
        if inactive {
            let mut stream = composition.pairing_requests.open();
            let pairing = self.remote_connection_pairing.clone();
            let events = self.host_events.clone();
            self.remote_connection_pairing_task = Some(self.runtime_handle.spawn(async move {
                while let Some(outcome) = stream.next().await {
                    *pairing.lock().expect("pairing projection poisoned") = Some(outcome);
                    let _ = events.send(HostEvent {
                        method: "remoteConnection/changed",
                        result: Ok(json!(true)),
                    });
                }
            }));
        }
    }

    fn leave_remote_connection_settings(&mut self) {
        if let Some(composition) = &self.remote_connection {
            composition.settings_leave();
        }
        if let Some(task) = self.remote_connection_pairing_task.take() {
            task.abort();
        }
        *self
            .remote_connection_pairing
            .lock()
            .expect("pairing projection poisoned") = None;
    }

    fn settings_rows(&self, cx: &App) -> Vec<SettingsSectionRow> {
        let locale = cx.global::<Catalog>().locale();
        let language = locale.code();
        let models = ModelsCopy::current(cx);
        let mut rows = Vec::new();
        if let Ok(entries) = self
            .browser_settings_report
            .registry
            .entries(SETTINGS_SECTIONS_SLOT)
        {
            for entry in entries {
                let Some(section) = entry.value.downcast_ref::<SettingsSectionContribution>()
                else {
                    continue;
                };
                let label = match section.id.as_str() {
                    "account" => account_copy(locale, "nav").unwrap_or("Account").into(),
                    "general" => settings_shell::copy(locale, "general.nav").into(),
                    "models" => models.text("nav"),
                    "agent-presets" => AgentPresetCopy::new(locale).t("nav").to_string().into(),
                    "plugins" => plugin_copy(language, "settingsEntry", &[]),
                    _ => continue,
                };
                rows.push(SettingsSectionRow {
                    id: section.id.clone().into(),
                    order: section.order,
                    label,
                });
            }
        }
        if self.remote_connection_available {
            rows.push(SettingsSectionRow {
                id: "remote-connection".into(),
                order: 25,
                label: remote_connection::remote_connection_copy(language, "title").into(),
            });
        }
        rows.sort_by_key(|row| row.order);
        rows
        self.settings_sections
            .rows(locale)
            .iter()
            .map(|row| SettingsSectionRow {
                id: row.id.clone(),
                order: row.order,
                label: row.label.clone(),
            })
            .collect()
    }

    fn settings_row(
        &self,
        title: impl Into<SharedString>,
        description: Option<SharedString>,
        control: Option<gpui::AnyElement>,
        cx: &App,
    ) -> Div {
        let p = cx.theme().palette;
        let mut text = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(3.0))
            .pr(px(24.0))
            .child(
                truncated(title.into())
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(p.alias_label_primary),
            );
        if let Some(description) = description {
            text = text.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_tertiary)
                    .child(description),
            );
        }
        let mut row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .py(px(14.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l2)
            .child(text);
        if let Some(control) = control {
            row = row.child(control);
        }
        row
    }

    fn settings_button(
        &self,
        id: &'static str,
        label: SharedString,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = cx.theme().palette;
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .min_w(px(88.0))
            .h(px(34.0))
            .px(px(12.0))
            .rounded(px(radius::MD))
            .bg(p.alias_bg_module_platform)
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .cursor_pointer()
            .text_size(px(13.0))
            .text_color(p.alias_label_primary)
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
            .into_any_element()
    }

    fn remote_settings_button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: SharedString,
        enabled: bool,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = cx.theme().palette;
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .min_w(px(72.0))
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(radius::MD))
            .bg(p.alias_bg_module_platform)
            .hover(move |s| {
                if enabled {
                    s.bg(p.alias_interactive_bg_hover)
                } else {
                    s
                }
            })
            .cursor_pointer()
            .text_size(px(12.0))
            .text_color(if enabled {
                p.alias_label_primary
            } else {
                p.alias_label_tertiary
            })
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                if enabled {
                    on_click(this, window, cx)
                }
            }))
            .into_any_element()
    }

    fn remote_connection_settings_body(&mut self, cx: &mut Context<Self>) -> Div {
        self.drain_remote_connection_clipboard(cx);
        let locale = cx.global::<Catalog>().locale();
        let language = locale.code();
        let t = |key: &str| remote_connection::remote_connection_copy(language, key);
        let p = cx.theme().palette;
        let mut section = div().flex().flex_col().w_full().gap(px(18.0)).child(
            div()
                .text_size(px(20.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.alias_label_primary)
                .child(t("title")),
        );
        let Some(composition) = self.remote_connection.clone() else {
            return section.child(
                div()
                    .py(px(12.0))
                    .text_size(px(13.0))
                    .text_color(p.alias_label_secondary)
                    .child(t("loading")),
            );
        };

        let connection_state = composition.connection.store.get_snapshot();
        let link_state = composition.login_link.store.get_snapshot();
        let approval_state = composition.approval.state.get_snapshot();
        if remote_connection::section_initial_loading(&connection_state) {
            section = section.child(
                div()
                    .py(px(12.0))
                    .text_size(px(13.0))
                    .text_color(p.alias_label_secondary)
                    .child(t("loading")),
            );
        } else {
            match remote_connection::connection_notice(&connection_state, |key| t(key).to_owned()) {
                ConnectionNoticeModel::Hidden => {}
                ConnectionNoticeModel::Description => {
                    section = section.child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(p.alias_label_secondary)
                            .child(t("addressDescription")),
                    );
                }
                ConnectionNoticeModel::Caution { message, steps } => {
                    let mut caution = div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .p(px(12.0))
                        .rounded(px(radius::MD))
                        .bg(p.alias_bg_layer_2)
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_state_error_primary)
                        .child(message);
                    for step in steps {
                        caution = caution.child(step);
                    }
                    section = section.child(caution);
                }
            }

            let access = remote_connection::access_address_card(&connection_state, &link_state);
            let mut access_card = div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .p(px(14.0))
                .rounded(px(radius::LG))
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_module_platform)
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .child(t("addressTitle")),
                );
            if !connection_state
                .deployment
                .as_ref()
                .is_some_and(|deployment| deployment.available())
                && let Some(error) = access.error
            {
                let key = match error {
                    RemoteConnectionFailure::LoadFailed => "loadFailed",
                    RemoteConnectionFailure::CreateFailed => "createFailed",
                    RemoteConnectionFailure::CancelFailed => "cancelFailed",
                    RemoteConnectionFailure::StatusFailed => "statusFailed",
                };
                access_card = access_card
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_state_error_primary)
                            .child(t(key)),
                    )
                    .child(self.remote_settings_button(
                        "remote-connection-access-retry",
                        t("retry").into(),
                        true,
                        |this, _, _| {
                            if let Some(composition) = this.remote_connection.clone() {
                                let connection = composition.connection.clone();
                                let link = composition.login_link.clone();
                                this.runtime_handle.spawn(async move {
                                    connection.load().await;
                                    link.load().await;
                                });
                            }
                        },
                        cx,
                    ));
            }
            if let Some(displayed_url) = access.displayed_url.clone() {
                let copy = self.remote_settings_button(
                    "remote-connection-copy-link",
                    t("copyLink").into(),
                    !access.copy_disabled,
                    |this, _, _| {
                        if let Some(composition) = this.remote_connection.clone() {
                            let link = composition.login_link.clone();
                            this.runtime_handle.spawn(async move { link.copy().await });
                        }
                    },
                    cx,
                );
                access_card = access_card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(radius::MD))
                                .bg(p.alias_bg_layer_2)
                                .text_size(px(12.0))
                                .text_color(p.alias_label_secondary)
                                .child(truncated(displayed_url)),
                        )
                        .child(copy),
                );
            }
            if access.show_credential_warning {
                access_card = access_card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .p(px(10.0))
                        .rounded(px(radius::MD))
                        .bg(p.alias_bg_layer_2)
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_state_warn_primary)
                        .child(t("linkWarningTitle"))
                        .child(t("linkWarning"))
                        .when(access.http, |this| this.child(t("httpWarning"))),
                );
            }
            section = section.child(access_card);

            let available = connection_state
                .deployment
                .as_ref()
                .is_some_and(|deployment| deployment.available());
            if available {
                let qr = remote_connection::qr_login_card(&connection_state);
                let generate_label = if qr.regenerate {
                    t("regenerate")
                } else {
                    t("generate")
                };
                let generate = self.remote_settings_button(
                    "remote-connection-generate",
                    generate_label.into(),
                    !qr.busy,
                    |this, _, _| {
                        if let Some(composition) = this.remote_connection.clone() {
                            let connection = composition.connection.clone();
                            this.runtime_handle
                                .spawn(async move { connection.create().await });
                        }
                    },
                    cx,
                );
                let mut actions = div().flex().items_center().gap(px(8.0)).child(generate);
                if qr.show_cancel {
                    actions = actions.child(self.remote_settings_button(
                        "remote-connection-cancel",
                        t("cancel").into(),
                        !qr.busy,
                        |this, _, _| {
                            if let Some(composition) = this.remote_connection.clone() {
                                let connection = composition.connection.clone();
                                this.runtime_handle
                                    .spawn(async move { connection.cancel().await });
                            }
                        },
                        cx,
                    ));
                }
                let mut qr_card = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .p(px(14.0))
                    .rounded(px(radius::LG))
                    .border(px(0.5))
                    .border_color(p.alias_border_l2)
                    .bg(p.alias_bg_module_platform)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.alias_label_primary)
                                    .child(t("qrTitle")),
                            )
                            .child(actions),
                    );
                if qr.show_qr_body {
                    let mut body = div().flex().flex_col().gap(px(10.0));
                    if let Some(url) = qr.visible_ticket_url.clone() {
                        body = body.child(
                            div()
                                .p(px(8.0))
                                .rounded(px(radius::MD))
                                .bg(gpui::white())
                                .child(remote_qr_element(&url, gpui::black(), gpui::white())),
                        );
                    }
                    if qr.busy {
                        let key = match qr.progress_label.unwrap_or(RemoteConnectionPhase::Loading)
                        {
                            RemoteConnectionPhase::Creating => "creating",
                            RemoteConnectionPhase::Cancelling => "cancelling",
                            _ => "loading",
                        };
                        body = body.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_label_secondary)
                                .child(t(key)),
                        );
                    }
                    if qr.show_details {
                        body = body.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_label_secondary)
                                .child(
                                    t("expires")
                                        .replace("{seconds}", &qr.remaining_seconds.to_string()),
                                ),
                        );
                        body = body.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .p(px(10.0))
                                .rounded(px(radius::MD))
                                .bg(p.alias_bg_layer_2)
                                .text_size(px(12.0))
                                .line_height(px(18.0))
                                .text_color(p.alias_state_warn_primary)
                                .child(t("warningTitle"))
                                .child(t("warning"))
                                .when(qr.http, |this| this.child(t("httpWarning"))),
                        );
                    }
                    if qr.expired_notice {
                        body = body.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_state_error_primary)
                                .child(t("expired")),
                        );
                    }
                    if let Some(settled) = qr.settled_notice {
                        let key = match settled {
                            RemoteConnectionPhase::Used => "used",
                            _ => "replaced",
                        };
                        body = body.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_label_secondary)
                                .child(t(key)),
                        );
                    }
                    if let Some(error) = qr.error {
                        let key = match error {
                            RemoteConnectionFailure::LoadFailed => "loadFailed",
                            RemoteConnectionFailure::CreateFailed => "createFailed",
                            RemoteConnectionFailure::CancelFailed => "cancelFailed",
                            RemoteConnectionFailure::StatusFailed => "statusFailed",
                        };
                        body = body.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_state_error_primary)
                                .child(t(key)),
                        );
                    }
                    if qr.show_retry {
                        body = body.child(self.remote_settings_button(
                            "remote-connection-retry",
                            t("retry").into(),
                            true,
                            |this, _, _| {
                                if let Some(composition) = this.remote_connection.clone() {
                                    let connection = composition.connection.clone();
                                    let link = composition.login_link.clone();
                                    this.runtime_handle.spawn(async move {
                                        connection.load().await;
                                        link.load().await;
                                    });
                                }
                            },
                            cx,
                        ));
                    }
                    qr_card = qr_card.child(body);
                }
                section = section.child(qr_card);
            }
        }

        if approval_state.available {
            let pairing_outcome = self
                .remote_connection_pairing
                .lock()
                .expect("pairing projection poisoned")
                .clone();
            let mut pairing_card = div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .p(px(14.0))
                .rounded(px(radius::LG))
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_module_platform)
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .child(t("pairing.title")),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_label_secondary)
                        .child(t("pairing.description")),
                );
            match pairing_outcome {
                None => {
                    pairing_card = pairing_card.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_secondary)
                            .child(t("pairing.loading")),
                    );
                }
                Some(RemoteOutcome::Err { .. }) => {
                    pairing_card = pairing_card
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_state_error_primary)
                                .child(t("pairing.readFailed")),
                        )
                        .child(self.remote_settings_button(
                            "remote-pairing-retry",
                            t("pairing.retry").into(),
                            true,
                            |this, _, cx| {
                                if let Some(task) = this.remote_connection_pairing_task.take() {
                                    task.abort();
                                }
                                *this
                                    .remote_connection_pairing
                                    .lock()
                                    .expect("pairing projection poisoned") = None;
                                this.activate_remote_connection_settings(cx);
                            },
                            cx,
                        ));
                }
                Some(RemoteOutcome::Ok { value }) => {
                    if !value.requests.is_empty() {
                        pairing_card = pairing_card.child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(18.0))
                                .text_color(p.alias_state_warn_primary)
                                .child(t("pairing.permission")),
                        );
                    }
                    for request in value.requests.iter().take(64) {
                        let id = request.id.clone();
                        let approve = self.remote_settings_button(
                            SharedString::from(format!("remote-pairing-approve-{id}")),
                            t("pairing.approve").into(),
                            !approval_state.busy,
                            move |this, _, _| {
                                if let Some(composition) = this.remote_connection.clone() {
                                    let approval = composition.approval.clone();
                                    let id = id.clone();
                                    this.runtime_handle.spawn(async move {
                                        approval.decide(id, PairingDecision::Allow).await;
                                    });
                                }
                            },
                            cx,
                        );
                        let id = request.id.clone();
                        let deny = self.remote_settings_button(
                            SharedString::from(format!("remote-pairing-deny-{id}")),
                            t("pairing.deny").into(),
                            !approval_state.busy,
                            move |this, _, _| {
                                if let Some(composition) = this.remote_connection.clone() {
                                    let approval = composition.approval.clone();
                                    let id = id.clone();
                                    this.runtime_handle.spawn(async move {
                                        approval.decide(id, PairingDecision::Deny).await;
                                    });
                                }
                            },
                            cx,
                        );
                        let code = if request.code.chars().count() > 4 {
                            let prefix: String = request.code.chars().take(4).collect();
                            let rest: String = request.code.chars().skip(4).collect();
                            format!("{prefix} {rest}")
                        } else {
                            request.code.clone()
                        };
                        pairing_card = pairing_card.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .py(px(8.0))
                                .border_t(px(0.5))
                                .border_color(p.alias_border_l2)
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .text_color(p.alias_label_primary)
                                                .child(format!("{}: {code}", t("pairing.code"))),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(p.alias_label_tertiary)
                                                .child(format!(
                                                    "{}: {}",
                                                    t("pairing.sourceIp"),
                                                    request.source_ip.clone().unwrap_or_else(
                                                        || t("pairing.sourceIpUnknown").into()
                                                    )
                                                )),
                                        ),
                                )
                                .child(div().flex().gap(px(8.0)).child(approve).child(deny)),
                        );
                    }
                }
            }
            section = section.child(pairing_card);
        }
        section
    }

    fn general_settings_body(&mut self, cx: &mut Context<Self>) -> Div {
        let locale = cx.global::<Catalog>().locale();
        let p = cx.theme().palette;
        let mut col = div().flex().flex_col().w_full();

        let language_label = match locale {
            Locale::Zh => "中文",
            Locale::En => "English",
            Locale::Ja => "日本語",
            Locale::Es => "Español",
            Locale::Fr => "Français",
            Locale::De => "Deutsch",
            Locale::Ru => "Русский",
            Locale::Pt => "Português",
        };
        let language_title = match locale {
            Locale::Zh => "语言",
            Locale::Ja => "言語",
            Locale::Es => "Idioma",
            Locale::Fr => "Langue",
            Locale::De => "Sprache",
            Locale::Ru => "Язык",
            Locale::Pt => "Idioma",
            Locale::En => "Language",
        };
        if self.settings_loading {
            col = col.child(
                div()
                    .py(px(8.0))
                    .text_size(px(13.0))
                    .text_color(p.alias_label_secondary)
                    .child(cx.t(ns::COMMON, "loading")),
            );
        }
        if self.settings_error.is_some() {
            col = col.child(
                div()
                    .py(px(8.0))
                    .text_size(px(13.0))
                    .text_color(p.alias_state_error_primary)
                    .child(cx.t(ns::COMMON, "load.failed")),
            );
        }

        let menu_open = self.language_menu_open;
        let mut language_control = div().relative().flex_none().child(
            div()
                .id("settings-language-selector")
                .flex()
                .items_center()
                .gap(px(12.0))
                .h(px(36.0))
                .px(px(14.0))
                .rounded(px(8.0))
                .bg(p.alias_bg_module_platform)
                .hover(|style| style.bg(p.alias_interactive_bg_hover))
                .cursor_pointer()
                .text_size(px(14.0))
                .text_color(p.alias_label_primary)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.language_menu_open = !this.language_menu_open;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(language_label)
                .child(
                    icon("chevron-down-outline")
                        .size(16.0)
                        .color(p.alias_label_secondary),
                ),
        );
        if menu_open {
            language_control = language_control.child(
                div()
                    .absolute()
                    .top(px(40.0))
                    .right(px(0.0))
                    .min_w(px(144.0))
                    .p(px(4.0))
                    .rounded(px(16.0))
                    .bg(p.alias_bg_layer_3)
                    .shadow(cx.theme().elevation_panel(p.alias_border_l2))
                    .flex()
                    .flex_col()
                    .children(
                        [
                            Locale::Zh,
                            Locale::En,
                            Locale::Ja,
                            Locale::Es,
                            Locale::Fr,
                            Locale::De,
                            Locale::Ru,
                            Locale::Pt,
                        ]
                        .into_iter()
                        .map(|option| {
                            let selected = option == locale;
                            div()
                                .id(SharedString::from(format!(
                                    "settings-language-option-{}",
                                    option.code()
                                )))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(16.0))
                                .h(px(34.0))
                                .px(px(8.0))
                                .rounded(px(12.0))
                                .cursor_pointer()
                                .text_size(px(13.0))
                                .text_color(p.alias_label_primary)
                                .hover(|style| style.bg(p.alias_interactive_bg_hover))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if this.settings_writable {
                                            this.select_locale(option, cx);
                                        }
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(option.endonym())
                                .child(div().w(px(16.0)).when(selected, |check| {
                                    check.child(
                                        icon("check-outline")
                                            .size(16.0)
                                            .color(p.alias_label_secondary),
                                    )
                                }))
                        }),
                    ),
            );
        }
        col = col
            .child(self.settings_row(
                language_title,
                None,
                Some(language_control.into_any_element()),
                cx,
            ))
            .child(self.appearance_row.clone())
            .child(self.font_settings_group.clone());

        let dev_title = settings_shell::copy(locale, "developerTools.title");
        let dev_description = settings_shell::copy(locale, "developerTools.description");
        let toggle_label = if self.developer_tools {
            cx.t(ns::COMMON, "close")
        } else {
            cx.t(ns::COMMON, "ok")
        };
        let enabled = self.developer_tools;
        col = col.child(
            self.settings_row(
                dev_title,
                Some(dev_description.into()),
                Some(
                    div()
                        .id("settings-developer-tools")
                        .flex()
                        .items_center()
                        .w(px(36.0))
                        .h(px(20.0))
                        .p(px(2.0))
                        .rounded(px(radius::PILL))
                        .cursor_pointer()
                        .bg(if enabled {
                            p.alias_brand_primary
                        } else {
                            p.alias_border_l1
                        })
                        .when(enabled, |d| d.justify_end())
                        .when(!enabled, |d| d.justify_start())
                        .child(
                            div()
                                .size(px(16.0))
                                .rounded(px(radius::PILL))
                                .bg(p.alias_label_on_color),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.developer_tools = !this.developer_tools;
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
                cx,
            ),
        );
        let _ = toggle_label;

        let shortcut_keys = self
            .shortcut_system
            .registry
            .catalog()
            .into_iter()
            .find(|row| row.id.0 == "shortcuts.open")
            .map_or_else(Vec::new, |row| row.keys);
        let shortcuts_copy = cx.global::<Catalog>();
        let mut shortcut_row = shortcut_ui::settings_row(
            shortcuts_copy
                .lookup("shortcuts", "settings")
                .unwrap_or("Keyboard shortcuts"),
            shortcuts_copy
                .lookup("shortcuts", "description")
                .unwrap_or("View and edit available shortcuts and input actions"),
            shortcuts_copy
                .lookup("shortcuts", "view")
                .unwrap_or("Edit shortcuts"),
            &shortcut_keys,
            p,
            cx.listener(|this, _, window, cx| this.open_shortcut_reference(window, cx)),
        );
        if !shortcut_keys.is_empty() {
            let label = shortcuts_copy
                .lookup("shortcuts", "global-hint")
                .unwrap_or("Open from anywhere")
                .to_owned();
            let keys = shortcut_keys.clone();
            shortcut_row = shortcut_row.tooltip(move |_, cx| {
                cx.new(|_| ShortcutTooltip {
                    label: label.clone().into(),
                    keys: keys.clone(),
                })
                .into()
            });
        }
        col = col.child(shortcut_row);

        col = col.child(
            self.settings_row(
                permission_copy::settings(locale, "title"),
                Some(permission_copy::settings(locale, "description").into()),
                Some(
        let permission_unavailable =
            self.settings_descriptor_ready && !self.settings_values.contains_key("permission");
        if !permission_unavailable {
            col = col.child(self.permission_picker.clone());
            let mut permission_error = self
                .permission_descriptor_error
                .clone()
                .or_else(|| self.permission_directory.failure().cloned())
                .or_else(|| self.permission_error.clone());
            if permission_error.is_none()
                && let Some(catalog) = self.permission_directory.value()
            {
                let configured = self
                    .setting("permission", "defaultPreset")
                    .and_then(Value::as_str);
                let revision = self
                    .settings_values
                    .get("permission")
                    .and_then(|namespace| namespace.get("revision"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                if catalog
                    .default_choices(configured, revision, self.settings_writable)
                    .is_err()
                {
                    permission_error =
                        Some("permission catalog does not advertise its current default".into());
                }
            }
            if let Some(error) = permission_error {
                col = col.child(
                    div()
                        .py(px(6.0))
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_label_tertiary)
                        .child(Self::bounded_text(&error, 240)),
                );
            }
        }

        // Oracle `configForms.whileServed` lifetimes: each feature row exists
        // only while the Host serves its owning settings namespace, so a
        // composition without the owner plugin shows no trace of the row.
        if self.settings_served.contains("action-cards") {
            col = col.child(
                self.settings_row(
                    action_cards_copy(locale, "settings.title")
                        .unwrap_or("Personalized recommendations"),
                    Some(
                        action_cards_copy(locale, "settings.description")
                            .unwrap_or("")
                            .into(),
                    ),
                    Some(
                        div()
                            .id("settings-action-cards")
                            .flex()
                            .items_center()
                            .w(px(36.0))
                            .h(px(20.0))
                            .p(px(2.0))
                            .rounded(px(radius::PILL))
                            .cursor_pointer()
                            .bg(if self.action_cards_enabled {
                                p.alias_brand_primary
                            } else {
                                p.alias_border_l1
                            })
                            .when(self.action_cards_enabled, |d| d.justify_end())
                            .when(!self.action_cards_enabled, |d| d.justify_start())
                            .child(
                                div()
                                    .size(px(16.0))
                                    .rounded(px(radius::PILL))
                                    .bg(p.alias_label_on_color),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let enabled = !this.action_cards_enabled;
                                this.action_cards_enabled = enabled;
                                this.persist_setting("action-cards", "enabled", json!(enabled));
                                cx.notify();
                            }))
                            .into_any_element(),
                    ),
                    cx,
                ),
            );
        }

        if self.settings_served.contains("session-log-deepseek") {
            col = col.child(
                self.settings_row(
                    session_log_copy(locale, "title").unwrap_or("Session log"),
                    Some(session_log_copy(locale, "description").unwrap_or("").into()),
                    Some(
                        div()
                            .id("settings-session-log-upload")
                            .flex()
                            .items_center()
                            .w(px(36.0))
                            .h(px(20.0))
                            .p(px(2.0))
                            .rounded(px(radius::PILL))
                            .cursor_pointer()
                            .bg(if self.session_log_upload {
                                p.alias_brand_primary
                            } else {
                                p.alias_border_l1
                            })
                            .when(self.session_log_upload, |d| d.justify_end())
                            .when(!self.session_log_upload, |d| d.justify_start())
                            .child(
                                div()
                                    .size(px(16.0))
                                    .rounded(px(radius::PILL))
                                    .bg(p.alias_label_on_color),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let enabled = !this.session_log_upload;
                                this.session_log_upload = enabled;
                                this.persist_setting(
                                    "session-log-deepseek",
                                    "enabled",
                                    json!(enabled),
                                );
                                cx.notify();
                            }))
                            .into_any_element(),
                    ),
                    cx,
                ),
            );
        }

        col.child(
            dsh_client_ui_settings_general::units::u158b::views::render_current_version_row(
                env!("CARGO_PKG_VERSION"),
                locale,
                cx,
            ),
        )
        let channel_snapshot = self.settings_desktop_channel.snapshot().clone();
        col = col.child(desktop_shell::views::render_desktop_channel_row(
            &channel_snapshot,
            self.desktop_channel_menu_open,
            locale,
            &self.settings_dispatch,
            cx,
        ));

        if let Some(version) = client_build_version() {
            col = col.child(desktop_shell::views::render_current_version_row(
                version, locale, cx,
            ));
        }
        col
    }

    fn simple_settings_body(&self, active: &str, cx: &mut Context<Self>) -> Div {
        let locale = cx.global::<Catalog>().locale();
        let p = cx.theme().palette;
        let title: SharedString = match active {
            "account" => account_copy(locale, "signedOut")
                .unwrap_or("Not signed in")
                .into(),
            "models" => ModelsCopy::current(cx).text("title").into(),
            "agent-presets" => AgentPresetCopy::new(locale).t("sectionIntro"),
            "plugins" => plugin_copy(locale.code(), "manager.title", &[]).into(),
            _ => active.to_string().into(),
        };
        let detail: SharedString = match active {
            "account" => account_copy(locale, "profileUnavailable")
                .unwrap_or("Account details are not available yet.")
                .into(),
            "models" => ModelsCopy::current(cx).text("intro").into(),
            "agent-presets" => AgentPresetCopy::new(locale).t("sectionIntro"),
            "plugins" => plugin_copy(locale.code(), "manager.search.placeholder", &[]).into(),
            _ => "".into(),
        };
        let mut body = div().flex().flex_col().gap(px(12.0)).w_full().child(
            div()
                .text_size(px(15.0))
                .line_height(px(22.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.alias_label_primary)
                .child(title),
        );
        if !detail.is_empty() {
            body = body.child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(p.alias_label_secondary)
                    .child(detail),
            );
        }
        if active == "plugins" {
            let preset_roster = Self::agent_preset_roster_view_state(
                &self.agent_preset_roster_controller.store.snapshot(),
            );
            let preset_copy = AgentPresetCopy::new(locale);
            let shell = cx.entity();
            let close_settings = self.settings_dispatch.clone();
            let start_creator = Rc::new(move |window: &mut Window, cx: &mut App| {
                close_settings(settings_shell::Gesture::Close, window, cx);
                let _ = shell.update(cx, |this, cx| {
                    this.start_creator_session(cx);
                });
            }) as dsh_client_ui_agent_preset::units::u154a::Action;
            let dismiss = Rc::new(|_: &mut Window, _: &mut App| {})
                as dsh_client_ui_agent_preset::units::u154a::Action;
            body = body.child(agent_preset_create_plugin_menu_item(
                &preset_roster,
                &preset_copy,
                dismiss,
                start_creator,
                cx,
            ));
            if let Some(bundles) = &self.plugin_bundles {
                if let Some(bundles) = bundles.as_array() {
                    for bundle in bundles {
                        let name = bundle.get("name").and_then(Value::as_str).unwrap_or("");
                        let description = bundle
                            .get("description")
                            .and_then(Value::as_str)
                            .or_else(|| {
                                bundle
                                    .pointer("/meta/description/english")
                                    .and_then(Value::as_str)
                            });
                        let enabled = bundle
                            .get("enabled")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        body =
                            body.child(
                                self.settings_row(
                                    SharedString::from(name.to_owned()),
                                    description.map(|text| SharedString::from(text.to_owned())),
                                    Some(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(if enabled {
                                                p.alias_brand_primary
                                            } else {
                                                p.alias_label_tertiary
                                            })
                                            .child(
                                                icon(if enabled {
                                                    "check-outline"
                                                } else {
                                                    "close-outline"
                                                })
                                                .size(14.0)
                                                .color(if enabled {
                                                    p.alias_brand_primary
                                                } else {
                                                    p.alias_label_tertiary
                                                }),
                                            )
                                            .into_any_element(),
                                    ),
                                    cx,
                                ),
                            );
        if active == "agent-presets" {
            if let Some(roster) = &self.agent_presets {
                if let Some(presets) = roster.get("presets").and_then(Value::as_array) {
                    for preset in presets {
                        let id = preset.get("id").and_then(Value::as_str).unwrap_or("");
                        let copy = AgentPresetCopy::new(locale);
                        let builtin = match id {
                            "standard" => Some(copy.t("presetStandardName")),
                            "ptc" => Some(copy.t("presetPtcName")),
                            "minimal" => Some(copy.t("presetMinimalName")),
                            "cordis" => Some(copy.t("presetCordisName")),
                            _ => None,
                        };
                        let name = builtin.unwrap_or_else(|| {
                            SharedString::from(
                                preset
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or(id)
                                    .to_owned(),
                            )
                        });
                        let description = preset
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .unwrap_or_else(|| copy.t("noDescription").to_string());
                        let mut row = self.settings_row(name, Some(description.into()), None, cx);
                        if preset.get("broken").and_then(Value::as_str).is_some() {
                            row = row.child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(p.alias_state_error_primary)
                                    .child(copy.t("brokenBadge")),
                            );
                        }
                        body = body.child(row);
                    }
                }
            } else {
                body = body.child(
                    div()
                        .text_color(p.alias_label_secondary)
                        .child(cx.t(ns::COMMON, "loading")),
                );
            }
        }
        body
    }

    fn agent_presets_settings_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let state =
            Self::agent_preset_view_state(&self.agent_preset_section_controller.store().snapshot());
        self.agent_preset_section.update(cx, |view, cx| {
            view.update(state, self.developer_tools, window, cx);
        });
        self.agent_preset_section.clone().into_any_element()
    }

    fn settings_section_body(
        &mut self,
        active: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(active) = active else {
            return div().into_any_element();
        };
        let registry = self.settings_sections.clone();
        registry
            .render_in_context(active, self, window, cx)
            .unwrap_or_else(|| div().into_any_element())
        match active.unwrap_or("general") {
            "general" => self.general_settings_body(cx).into_any_element(),
            "models" => self.models_section.clone().into_any_element(),
            "account" => self
                .account_ui
                .update(cx, |ui, cx| ui.render_section(window, cx)),
            "plugins" => self.plugin_manager_surface.clone().into_any_element(),
            "remote-connection" => self.remote_connection_settings_body(cx).into_any_element(),
            "agent-presets" => {
                let state = Self::agent_preset_view_state(
                    &self.agent_preset_section_controller.store().snapshot(),
                );
                self.agent_preset_section.update(cx, |view, cx| {
                    view.update(state, self.developer_tools, window, cx);
                });
                self.agent_preset_section.clone().into_any_element()
            }
            other => self.simple_settings_body(other, cx).into_any_element(),
        }
        let registry = self.settings_sections.clone();
        registry
            .render_in_context(active.unwrap_or("general"), self, window, cx)
            .unwrap_or_else(|| div().into_any_element())
    }

    fn workspace_panel(
        &self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let action_button = |id: &'static str, label: &'static str, enabled: bool| {
            div()
                .id(id)
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(radius::SM))
                .bg(if enabled {
                    p.specific_selector
                } else {
                    p.alias_bg_base
                })
                .text_color(if enabled {
                    p.alias_label_primary
                } else {
                    p.alias_label_tertiary
                })
                .text_size(px(11.0))
                .line_height(px(16.0))
                .cursor_pointer()
                .child(label)
        };
        let selected = self.selected_file.is_some();
        let toolbar = div()
            .flex()
            .flex_wrap()
            .gap(px(4.0))
            .px(px(8.0))
            .pb(px(6.0))
            .child(
                action_button("workspace-new-file", "New file", true).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.begin_file_operation(FileOperationKind::NewFile, window, cx)
                    },
                )),
            )
            .child(
                action_button("workspace-new-folder", "New folder", true).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.begin_file_operation(FileOperationKind::NewFolder, window, cx)
                    },
                )),
            )
            .child(
                action_button("workspace-rename", "Rename", selected).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.begin_file_operation(FileOperationKind::Rename, window, cx)
                    },
                )),
            )
            .child(
                action_button("workspace-delete", "Delete", selected).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.begin_file_operation(FileOperationKind::Delete, window, cx)
                    },
                )),
            )
            .child(
                action_button("workspace-refresh", "Refresh", true)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_workspace(cx))),
            )
            .child(
                action_button("workspace-reveal", "Reveal", true).on_click(cx.listener(
                    |this, _, _, cx| this.spawn_open_selected(OpenTargetOperation::Reveal, cx),
                )),
            );
        let operation_editor = self.operation.as_ref().map(|operation| {
            let kind = match operation.kind {
                FileOperationKind::NewFile => "New file",
                FileOperationKind::NewFolder => "New folder",
                FileOperationKind::Rename => "Rename",
                FileOperationKind::Delete => "Delete (Enter confirms)",
            };
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .mx(px(8.0))
                .mb(px(6.0))
                .px(px(7.0))
                .py(px(5.0))
                .rounded(px(radius::SM))
                .bg(p.specific_input_major)
                .track_focus(&self.operation_focus)
                .on_key_down(cx.listener(Self::file_operation_key))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, _| {
                        window.focus(&this.operation_focus);
                    }),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.alias_label_secondary)
                        .child(kind),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_primary)
                        .child(if operation.draft.is_empty() {
                            SharedString::from("type name/path")
                        } else {
                            SharedString::from(operation.draft.clone())
                        }),
                )
        });
        let status = self
            .workspace_error
            .as_ref()
            .map(|message| (message.clone(), p.alias_state_warn_label))
            .or_else(|| {
                self.workspace_status
                    .as_ref()
                    .map(|message| (message.clone(), p.alias_label_secondary))
            })
            .map(|(message, color)| {
                div()
                    .px(px(8.0))
                    .pb(px(4.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(color)
                    .child(truncated(SharedString::from(message)))
            });
        let navigator = div()
            .flex_none()
            .h(px(250.0))
            .border_b_1()
            .border_color(p.alias_border_l2)
            .child(self.files_navigator.clone());
        let preview = div()
            .flex_1()
            .min_h_0()
            .child(self.document_preview.clone());
        let open_row = div()
            .flex_none()
            .px(px(8.0))
            .py(px(5.0))
            .border_b_1()
            .border_color(p.alias_border_l2)
            .child(self.open_target.clone());
        div()
            .flex()
            .flex_col()
            .w(px(width))
            .h_full()
            .border_l_1()
            .border_color(p.alias_border_l2)
            .bg(p.alias_bg_layer_1)
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.bg(p.alias_state_business_tertiary)
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.import_external_paths(paths.paths(), cx)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(42.0))
                    .px(px(10.0))
                    .border_b_1()
                    .border_color(p.alias_border_l2)
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.alias_label_primary)
                            .child(self.workspace.as_ref().map_or_else(
                                || SharedString::from("Workspace files"),
                                |workspace| SharedString::from(workspace.root_title()),
                            )),
                    )
                    .child(
                        div()
                            .id("workspace-close")
                            .cursor_pointer()
                            .px(px(5.0))
                            .text_color(p.alias_label_secondary)
                            .child("×")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.files_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(toolbar)
            .children(operation_editor)
            .children(status)
            .child(navigator)
            .child(open_row)
            .child(preview)
            .child(
                div()
                    .flex_none()
                    .px(px(8.0))
                    .py(px(4.0))
                    .text_size(px(10.0))
                    .text_color(p.alias_label_tertiary)
                    .child(if self.workspace_truncated {
                        "Listing/search truncated; narrow the query."
                    } else {
                        "Drop files here to import them."
                    }),
            )
    }

    /// Composer-dock statistics readings: every figure rides the durable
    /// whole-log projections, with the window-scoped fold as the exact oracle
    /// fallback while no `sessionStats` value is served.
    fn stat_pill_models(&self, cx: &App) -> (Option<StatPillModel>, Option<StatPillModel>) {
        let runtime = self.runtime.read(cx);
        let Some(session) = runtime.session.clone() else {
            return (None, None);
        };
        let mode = self
            .setting("chat", "performanceUsage")
            .and_then(Value::as_str)
            .and_then(PerformanceUsageMode::parse)
            .unwrap_or_default();
        let locale = cx
            .try_global::<Catalog>()
            .map_or(Locale::En, |catalog| catalog.locale());
        let stats = session_stats_projection(|key| session.projections.get(key))
            .map(WindowStats::from)
            .unwrap_or(runtime.window_stats);
        let usage = token_usage_projection(|key| session.projections.get(key));
        (
            activity_pill_model(stats, mode, locale),
            usage_pill_model(usage.as_ref(), mode, locale),
        )
    }

    fn composer(
        &mut self,
        hero: bool,
        column: f32,
        transcript: &BrowserTranscriptSnapshot,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let token = theme.typography.composer();
        let family = theme.typography.text_family.clone();
        let shadow = theme.elevation_soft(p.alias_border_l2);
        let empty = self.composer.read(cx).draft().text().is_empty();
        let input = div()
            .relative()
            .min_h(px(if hero {
                cm::INPUT_MIN_HERO
            } else {
                cm::INPUT_MIN_DOCKED
            }))
            .max_h(px(cm::TEXT_MAX_HEIGHT))
            .mr(px(cm::SCROLL_MARGIN_RIGHT))
            .pt(px(cm::INPUT_PADDING.0))
            .pr(px(cm::INPUT_PADDING.1))
            .pl(px(cm::INPUT_PADDING.3))
            .font_family(family)
            .text_color(p.alias_label_primary)
            .child(self.composer.clone());
        let round = |id: &'static str, glyph: &'static str, bg, fg| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(cm::ROUND_BUTTON))
                .rounded(px(radius::PILL))
                .cursor_pointer()
                .bg(bg)
                .child(icon(glyph).size(16.0).color(fg))
        };
        let send = round(
            "composer-send",
            "send-outline",
            p.alias_button_info_fill,
            p.alias_label_on_color,
        )
        .when(empty, |b| b.opacity(0.4).cursor_default())
        .on_click(cx.listener(|this, _, window, cx| this.send(&SendMessage, window, cx)));
        let (session_stats_value, token_usage_value, fallback_stats) = {
            let runtime = self.runtime.read(cx);
            let session = runtime.session.as_ref();
            (
                session.and_then(|session| session.projections.get(SESSION_STATS_KEY)),
                session.and_then(|session| session.projections.get(TOKEN_USAGE_KEY)),
                runtime.assembler.stats_fallback(),
            )
        };
        let performance_mode = self
            .setting("ui-chat", "performanceUsage")
            .and_then(Value::as_str)
            .and_then(PerformanceUsageMode::parse)
            .unwrap_or_default();
        if self.composer_stats_mode != performance_mode {
            // Compact replaces dialog pills with static readings. As in the
            // oracle's component replacement, that transition discards open
            // dialog state instead of restoring a stale dialog on the way back.
            self.composer_stats_mode = performance_mode;
            self.composer_stats_open = ComposerStatsOpen::default();
        }
        let locale = cx.global::<Catalog>().locale();
        let (activity_stat, usage_stat) = stats_pills::composer_stat_models(
            session_stats_value.as_ref(),
            token_usage_value.as_ref(),
            fallback_stats,
            performance_mode,
            locale,
        );
        let stat_entries = if hero {
            Vec::new()
        } else {
            resolve_composer_dock_entries(builtin_composer_dock_entries())
                .into_iter()
                .filter_map(|entry| match entry.component {
                    "ActivityPill" => activity_stat.as_ref().map(|stat| {
                        stats_pills::render_stat_pill(
                            stat,
                            self.composer_stats_open,
                            &self.composer_stats_dispatch,
                            cx,
                        )
                    }),
                    "UsagePill" => usage_stat.as_ref().map(|stat| {
                        stats_pills::render_stat_pill(
                            stat,
                            self.composer_stats_open,
                            &self.composer_stats_dispatch,
                            cx,
                        )
                    }),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let card = div()
            .id("composer-card")
            .flex()
            .flex_col()
            .gap(px(cm::CARD_GAP))
            .w_full()
            .max_w(px(cm::card_max_width(column)))
            .pt(px(cm::CARD_PADDING_TOP))
            .rounded(px(cm::CARD_RADIUS))
            .bg(p.specific_input_major)
            .shadow(shadow)
            .text_size(px(token.size))
            .line_height(px(token.line_height))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    let focus = this.composer.read(cx).focus_handle(cx);
                    window.focus(&focus);
                    cx.notify();
                }),
            )
            .child(input)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(cm::ROW_GAP))
                    .pt(px(cm::ROW_PADDING.0))
                    .px(px(cm::ROW_PADDING.1))
                    .pb(px(cm::ROW_PADDING.2))
                    .child(round(
                        "composer-add",
                        "plus-outline",
                        p.specific_selector,
                        p.alias_label_primary,
                    ))
                    .child(send),
            );
        let (projections, session_connected) = {
            let runtime = self.runtime.read(cx);
            (runtime.composer_projections, runtime.session.is_some())
        };
        let locale = cx.global::<Catalog>().locale();
        let stats: WindowStats = projections
            .session_stats
            .map(Into::into)
            .unwrap_or_else(|| derive_stats_from_browser_rows(&transcript.rows));
        let mode = self.performance_usage_mode();
        let activity = activity_pill_model(stats, mode, locale);
        let usage = usage_pill_model(projections.token_usage.as_ref(), mode, locale);
        let stat_entries = if !hero && session_connected {
            render_stats_pills(
                activity.as_ref(),
                usage.as_ref(),
                self.composer_stats_open,
                &self.composer_stats_dispatch,
                cx,
            )
        } else {
            Vec::new()
        };
        let meter = render_context_meter(
            &self.context_meter,
            locale.code(),
            &self.context_meter_dispatch,
            cx,
        );
        let mut dock = div()
            .id("composer-dock")
            .flex()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .max_w_full()
            .pt(px(4.0));
        if !hero {
            dock = dock.min_h(px(22.0));
        }
        for entry in stat_entries {
            dock = dock.child(entry);
        }
        if let Some(meter) = meter {
            dock = dock.child(meter);
        }
        let mut root = div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .child(div().flex().justify_center().w_full().child(card))
            .child(dock);
        if !hero {
            root = root.pb(px(4.0));
        }
        root
        // The composer dock: replacement-compatible `conversation.composer.dock`
        // entries (activity, usage) in registration order. The hero variant
        // hides the empty row entirely; the docked composer reserves one
        // statistics row so late projection values never shift its height.
        let (activity, usage) = if hero {
            (None, None)
        } else {
            self.stat_pill_models(cx)
        };
        let pills = render_stats_pills(
            activity.as_ref(),
            usage.as_ref(),
            self.composer_stats_open,
            &self.composer_stats_dispatch,
            cx,
        );
        let mut root = div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .child(div().flex().justify_center().w_full().child(card));
        if hero && pills.is_empty() {
            return root;
        }
        let mut dock = div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .max_w_full()
            .pt(px(4.0));
        if !hero {
            dock = dock.min_h(px(22.0));
        }
        root.child(dock.children(pills))
    }

    fn terminal_header_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let label = terminal_copy(cx, "title", &[]);
        div()
            .id("conversation-terminal-toggle")
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(px(radius::MD))
            .cursor_pointer()
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
            .on_click(
                cx.listener(|this, _, window, cx| {
                    this.toggle_terminal(&ToggleTerminal, window, cx)
                }),
            )
            .child(icon("code-outline").size(16.0).color(p.alias_label_primary))
    }

    fn conversation(
        &self,
        column: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let platform = theme.platform;
        let typography = theme.typography.clone();
        let terminal_header_button = self.terminal_header_button(cx);
        let runtime_state = self.runtime.read(cx);
        let snapshot = runtime_state.snapshot();
        let runtime_error = runtime_state.error.clone();
        let workflow_nodes = self.central_engine.view_nodes("chat");
        let blank =
            snapshot.rows.is_empty() && workflow_nodes.is_empty() && runtime_error.is_none();
        let agent_preset_session = self.sync_agent_preset_current_session(cx);
        let seat_state = Self::agent_preset_seat_view_state(
            &self.agent_preset_seat_controller.store().snapshot(),
        );
        let seat_developer_tools = *self.agent_preset_developer_tools.snapshot();
        self.agent_preset_seat.update(cx, |view, cx| {
            view.update(seat_state, seat_developer_tools, window, cx);
        });
        let agent_preset_roster = Self::agent_preset_roster_view_state(
            &self.agent_preset_roster_controller.store.snapshot(),
        );
        let agent_preset_copy = AgentPresetCopy::new(cx.global::<Catalog>().locale());
        // Whole-second running clock: one latched task per running stretch,
        // so ticks never announce themselves or multiply across renders.
        if snapshot.running && !self.running_clock_active.get() {
            self.running_clock_active.set(true);
            let runtime = self.runtime.clone();
            cx.spawn(async move |this, cx| {
                loop {
                    gpui::Timer::after(Duration::from_millis(LIVE_RUN_CLOCK_INTERVAL_MS)).await;
                    let still_running = runtime
                        .update(cx, |runtime, _| runtime.snapshot().running)
                        .unwrap_or(false);
                    if !still_running {
                        break;
                    }
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
                let _ = this.update(cx, |this, _| {
                    this.running_clock_active.set(false);
                });
            })
            .detach();
        }
        let chat_language = cx
            .try_global::<Catalog>()
            .map_or(Locale::En, |catalog| catalog.locale())
            .code();
        let right_expanded = self.right_sidebar.read(cx).controller.is_expanded();
        let clearance = if self.sidebar_open {
            0.0
        } else {
            leading_chrome_clearance(platform, window.is_fullscreen())
        };
        let title: SharedString = snapshot
            .rows
            .iter()
            .find_map(|node| match node {
                BrowserTranscriptRow::Surface(row)
                    if row.kind == "user" || row.kind == "steering" =>
                {
                    Some(SharedString::from(content_text(&row.content)))
                }
                _ => None,
            })
            .unwrap_or_else(|| cx.t(ns::SIDEBAR, "session.new.label"));
        let header = div()
            .flex()
            .flex_none()
            .items_start()
            .w_full()
            .min_h(px(if blank {
                conv::HEADER_BLANK_HEIGHT
            } else {
                conv::HEADER_MIN_HEIGHT
            }))
            .pt(px(conv::HEADER_PADDING_TOP))
            .pl(px(conv::HEADER_PADDING_LEFT + clearance))
            .pr(px(conv::HEADER_PADDING_RIGHT))
            .window_drag_region()
            .when(!blank, |h| {
                let mut title_row = div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w_0()
                    .min_h(px(conv::TITLE_ROW_MIN_HEIGHT))
                    .child(
                        truncated(title)
                            .text_size(px(16.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.alias_label_primary),
                    );
                if let Some(label) = agent_preset_header_label(
                    agent_preset_session
                        .as_ref()
                        .and_then(|session| session.agent_preset.as_deref()),
                    &agent_preset_roster,
                    column,
                    &agent_preset_copy,
                    cx,
                ) {
                    title_row = title_row.child(label);
                }
                h.child(title_row)
            })
            .child(div().flex_1())
            .child(terminal_header_button)
            .when(!right_expanded, |h| {
                h.child(
                    icon_button("expand-right-sidebar", "panel-left-outline", 16.0, cx).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.right_sidebar.update(cx, |view, cx| {
                                view.controller.toggle_expanded();
                                cx.notify();
                            });
                            cx.notify();
                        }),
                    ),
                )
            })
            .when(platform.has_custom_titlebar(), |h| {
                h.child(windows_caption_controls(cx))
            });
        let body = if blank {
            div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .min_w_0()
                .px(px(conv::HERO_PADDING_X))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(conv::HERO_STACK_GAP))
                        .w_full()
                        .max_w(px(cm::card_max_width(column)))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_center()
                                .gap(px(conv::HERO_HEADLINE_GAP))
                                .text_size(px(conv::HERO_HEADLINE_SIZE))
                                .line_height(px(conv::HERO_HEADLINE_LINE_HEIGHT))
                                .font_weight(FontWeight(conv::HERO_HEADLINE_WEIGHT))
                                .text_color(p.alias_label_primary)
                                .child(FishLogo::new(36.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(conv::HERO_TITLE_GAP))
                                        .child(cx.t(ns::CONVERSATION, "hero.headline"))
                                        .child(
                                            div()
                                                .mt(px(2.0))
                                                .pt(px(1.0))
                                                .px(px(7.0))
                                                .border(px(0.5))
                                                .border_color(p.alias_interactive_bg_hover)
                                                .rounded(px(radius::PILL))
                                                .bg(p.alias_state_business_tertiary)
                                                .text_color(p.alias_label_primary_bluish)
                                                .font_family(typography.code_family.clone())
                                                .text_size(px(12.0))
                                                .line_height(px(18.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .whitespace_nowrap()
                                                .child(cx.t(ns::CONVERSATION, "hero.preview")),
                                        ),
                                ),
                        )
                        .child(self.agent_preset_seat.clone())
                        .child(self.composer(true, column, &snapshot, window, cx)),
                )
                .into_any_element()
        } else {
            let width = conv::chat_content_width(column);
            let mut transcript_rows = Vec::new();
            let mut resident_bytes = 0usize;
            let has_terminal_turn = runtime_state.entries.iter().any(|entry| {
                matches!(entry, api::SessionEventLikeEntry::Event(event) if event.event_type == "turn/end")
            });
            let chat_events: Vec<_> = if has_terminal_turn {
                runtime_state
                    .entries
                    .iter()
                    .filter_map(runtime_chat_event)
                    .collect()
            } else {
                Vec::new()
            };
            let mut terminal_rows = transcript_turn_status_rows(&chat_events, chat_language);
            for row in &mut terminal_rows {
                if let Row::TurnStatus { seq, .. } = row {
                    *seq *= 1024;
                }
            }
            let mut visible_rows = browser_rows_within(
                &snapshot,
                chat_language,
                self.transcript_limits.max_item_bytes,
            );
            visible_rows.extend(terminal_rows);
            visible_rows.sort_by_key(|row| match row {
                Row::User { seq, .. }
                | Row::Assistant { seq, .. }
                | Row::Reasoning { seq, .. }
                | Row::Process { seq, .. }
                | Row::Tool { seq, .. }
                | Row::Notice { seq, .. }
                | Row::Error { seq, .. }
                | Row::TurnStatus { seq, .. }
                | Row::TurnTail { seq, .. } => *seq,
                Row::RunningStatus { .. } => 0,
            });
            let session_running = runtime_state
                .session
                .as_ref()
                .map(|session| session.snapshot().running)
                .unwrap_or(false);
            if session_running || runtime_state.running_turn_start_ms.is_some() {
                visible_rows.push(Row::RunningStatus {
                    start_time_ms: runtime_state.running_turn_start_ms,
                    now_ms: chrono::Utc::now().timestamp_millis(),
                    holding: !session_running && runtime_state.running_turn_start_ms.is_some(),
                });
            }
            for row in visible_rows.into_iter().rev() {
                let row_bytes = row_resident_bytes(&row);
                if transcript_rows.len() >= self.transcript_limits.max_items
                    || resident_bytes + row_bytes > self.transcript_limits.max_bytes
                {
                    break;
                }
                resident_bytes += row_bytes;
                transcript_rows.push(row);
            }
            transcript_rows.reverse();
            let compaction_session = runtime_state.active_session_id.clone();
            let compaction_available = runtime_state.session_client.is_some()
                && runtime_state.sessions.is_some()
                && compaction_session.is_some();
            if let Some(session) = compaction_session.as_ref() {
                let prefix = format!("{}:", session.as_str());
                let mut retired = Vec::new();
                {
                    let mut states = self.compaction_interactions.borrow_mut();
                    for (row_seq, state) in states.iter_mut() {
                        if !state.identity.starts_with(&prefix)
                            && let Some(epoch) = state.cancel()
                        {
                            retired.push((*row_seq, epoch));
                        }
                    }
                    states.retain(|_, state| state.identity.starts_with(&prefix));
                }
                if !retired.is_empty() {
                    let mut cancellations = self.compaction_cancellations.borrow_mut();
                    for key in retired {
                        if let Some(cancellation) = cancellations.remove(&key) {
                            cancellation.cancel();
                        }
                    }
                }
            }
            let shell_weak = cx.weak_entity();
            let mut compaction_bindings: Vec<Option<CompactionRowBinding>> = Vec::new();
            for row in &transcript_rows {
                let Row::Compaction {
                    seq,
                    summary_event_seq,
                    ..
                } = row
                else {
                    compaction_bindings.push(None);
                    continue;
                };
                let available = compaction_available && summary_event_seq.is_some();
                let identity = format!(
                    "{}:{seq}:{}",
                    compaction_session
                        .as_ref()
                        .map(|session| session.as_str())
                        .unwrap_or("offline"),
                    summary_event_seq
                        .map(|summary_seq| summary_seq.to_string())
                        .unwrap_or_else(|| "none".into())
                );
                let interaction = {
                    let mut states = self.compaction_interactions.borrow_mut();
                    while states.len() >= 128 && !states.contains_key(seq) {
                        let Some(oldest) = states.keys().next().copied() else {
                            break;
                        };
                        states.remove(&oldest);
                    }
                    let state = states
                        .entry(*seq)
                        .or_insert_with(|| CompactionInteractionState::new(identity.clone()));
                    if let Some(retired) = state.reset_identity(identity) {
                        if let Some(cancellation) = self
                            .compaction_cancellations
                            .borrow_mut()
                            .remove(&(*seq, retired))
                        {
                            cancellation.cancel();
                        }
                    }
                    state.clone()
                };
                let open = if let (true, Some(summary_seq)) = (available, *summary_event_seq) {
                    let weak = shell_weak.clone();
                    let row_seq = *seq;
                    std::rc::Rc::new(move |_: &mut Window, cx: &mut App| {
                        let _ = weak.update(cx, |this, cx| {
                            this.open_compaction(row_seq, summary_seq, cx);
                        });
                    })
                        as dsh_client_ui_chat::units::u116b::controls::RowCallback
                } else {
                    std::rc::Rc::new(|_: &mut Window, _: &mut App| {})
                        as dsh_client_ui_chat::units::u116b::controls::RowCallback
                };
                compaction_bindings.push(Some(CompactionRowBinding {
                    available,
                    interaction,
                    open,
                }));
            }
            if let Some(error) = runtime_error {
                transcript_rows.push(Row::Error {
                    seq: 0,
                    text: error,
                });
                compaction_bindings.push(None);
            }
            let workflow_rows: Vec<_> = workflow_nodes
                .iter()
                .filter_map(|node| self.workflow_panels.get(&node.key).cloned())
                .collect();
            let chat_row_count = transcript_rows.len();
            let workflow_row_count = workflow_rows.len();
            // Session-level running indicator at the running Turn's tail: it
            // follows the transcript rows while the Session runs. The hidden
            // holding slot after a stop belongs to the Turn actions row, whose
            // data path is not yet assembled in this shell.
            let running_tail = usize::from(snapshot.running);
            let turn_start_ms = runtime_state.turn_start_ms;
            let row_count = chat_row_count + workflow_row_count + running_tail;
            if self.transcript_list.item_count() != row_count {
                self.transcript_list.reset(row_count);
            }
            let transcript_list = gpui::list(self.transcript_list.clone(), move |index, _, cx| {
                let row = if index < chat_row_count {
                    render_row(&transcript_rows[index], cx)
                } else if index - chat_row_count < workflow_row_count {
                    render_row_with_compaction(
                        &transcript_rows[index],
                        compaction_bindings[index].as_ref(),
                        cx,
                    )
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .child(workflow_rows[index - chat_row_count].clone())
                        .into_any_element()
                } else {
                    let locale = cx
                        .try_global::<Catalog>()
                        .map_or(Locale::En, |catalog| catalog.locale());
                    render_running_status(
                        turn_start_ms,
                        chrono::Local::now().timestamp_millis(),
                        false,
                        locale,
                        cx,
                    )
                };
                div()
                    .flex()
                    .justify_center()
                    .w_full()
                    .pt(px(if index == 0 { 16.0 } else { 8.0 }))
                    .pb(px(if index + 1 == row_count { 16.0 } else { 8.0 }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(width))
                            .max_w(relative(1.0))
                            .child(row),
                    )
                    .into_any_element()
            })
            .w_full()
            .h_full();
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(list_scroll_area(
                    &self.transcript_list,
                    Elevation::L1,
                    transcript_list,
                    cx,
                ))
                .child(
                    div()
                        .px(px(cm::SIDE_CLEARANCE))
                        .pb(px(cm::DOCK_BOTTOM))
                        .child(self.composer(false, column, &snapshot, window, cx)),
                )
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(p.alias_bg_base)
            .font_family(typography.text_family.clone())
            .child(header)
            .child(body)
    }
}

impl Render for HarnessShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_shortcut_catalog_locale(cx);
        self.sync_shortcut_reference(window, cx);
        if self.workspace_dirty {
            self.workspace_dirty = false;
            let snapshot = self.workspace_snapshot.clone();
            self.workspace_browser.update(cx, |browser, cx| {
                browser.replace_snapshot(snapshot, cx);
            });
        }
        let remote_session_id = {
            let runtime = self.runtime.read(cx);
            runtime
                .session_runtime
                .as_ref()
                .map(|owner| owner.reference.session_id().clone())
        };
        if let Some(session_id) = remote_session_id {
            if self.session_id.0 != session_id.as_str() {
                self.session_id = SessionId(session_id.as_str().to_owned());
                self.workflow_panels.clear();
                // The oracle remounts dock pills per session, so an open
                // statistics dialog never survives a session switch.
                self.composer_stats_open = ComposerStatsOpen::default();
            }
            if self.right_sidebar.read(cx).controller.session_id != session_id.as_str() {
                self.right_sidebar.update(cx, |view, cx| {
                    view.controller.session_id = session_id.as_str().to_owned();
                    cx.notify();
                });
            }
        }
        self.sync_terminal_session();
        let _ = self.ensure_terminal_service(cx);
        self.ensure_terminal_watch();
        self.sync_workspace_sessions(cx);
        self.sync_workflow_panels(window, cx);
        self.coordinate_settings_onboarding(window, cx);
        self.start_terminal_pump(cx);
        let viewport = f32::from(window.viewport_size().width);
        if layout::should_auto_collapse(self.last_viewport, viewport) {
            self.sidebar_open = false;
        }
        self.last_viewport = viewport;
        let presentation = SidebarPresentation::for_viewport(viewport);
        let drawer = presentation == SidebarPresentation::Drawer;
        let requested = if self.sidebar_open && !drawer {
            self.sidebar_width
        } else {
            0.0
        };
        let collapsed = if drawer {
            0.0
        } else {
            layout::SIDEBAR_COLLAPSED
        };
        let right_sidebar_width = {
            let controller = &self.right_sidebar.read(cx).controller;
            if controller.is_expanded() {
                controller.layout.width
            } else {
                0.0
            }
        };
        let terminal_width = if self.terminal_sidebar.is_expanded() {
            self.terminal_sidebar.layout.width
        } else {
            0.0
        };
        let files_width = if self.files_open {
            (viewport * layout::RIGHTBAR_DEFAULT_RATIO).max(layout::RIGHTBAR_MIN)
        } else {
            0.0
        };
        let rightbar = right_sidebar_width + terminal_width + files_width;
        let columns = layout::compute_columns(viewport, requested, rightbar, collapsed, false);
        let theme = cx.theme();
        let p = theme.palette;
        let background = theme.window_background();
        let mut root = div()
            .id("harness-shell")
            .relative()
            .flex()
            .size_full()
            .bg(background)
            .key_context("HarnessShell")
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::new_session))
            .on_action(cx.listener(Self::close_drawer))
            .on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(Self::new_terminal))
            .on_action(cx.listener(Self::toggle_files))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(|_, _: &FocusNext, window, _| window.focus_next()))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, _| window.focus_prev()))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if InputModality::set(cx, InputModality::Keyboard) {
                    cx.notify();
                }
            }))
            .capture_key_down(cx.listener(Self::shortcut_key_down))
            .on_key_down(cx.listener(Self::escape_key_down))
            .capture_key_up(cx.listener(Self::shortcut_key_up))
            .capture_any_mouse_down(cx.listener(|_, _, _, cx| {
                if InputModality::set(cx, InputModality::Pointer) {
                    cx.notify();
                if !this.settings_writable {
                    return;
                }
                let modifiers = event.keystroke.modifiers;
                if modifiers.function {
                    return;
                }
                let code = match event.keystroke.key.as_str() {
                    "=" => "Equal",
                    "-" => "Minus",
                    _ => return,
                };
                let gesture = FontSizeGesture {
                    code,
                    control: modifiers.control,
                    alt: modifiers.alt,
                    shift: modifiers.shift,
                    meta: modifiers.platform,
                    repeat: event.is_held,
                    region_terminal: this.terminal_focus.is_focused(window),
                    ..FontSizeGesture::default()
                };
                let Some(delta) = match_font_size_gesture(&gesture, cfg!(target_os = "macos"))
                else {
                    return;
                };
                this.theme_runtime.adjust_font_sizes(delta);
                this.theme_rows_changed(cx);
                cx.stop_propagation();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if InputModality::set(cx, InputModality::Pointer) {
                        cx.notify();
                    }
                    if this.language_menu_open {
                        this.language_menu_open = false;
                        cx.notify();
                    }
                }),
            )
            .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.notify()));
        if columns.sidebar > 0.0 {
            root = root.child(self.sidebar(columns.sidebar, false, window, cx));
        }
        root = root.child(self.conversation(columns.center, window, cx));
        if right_sidebar_width > 0.0 {
            root = root.child(self.right_sidebar.clone());
        }
        if terminal_width > 0.0 {
            let height = f32::from(window.viewport_size().height);
            root = root.child(self.terminal_sidebar(terminal_width, height, window, cx));
        }
        if files_width > 0.0 {
            root = root.child(self.workspace_panel(files_width, window, cx));
        }
        root = root.child(self.open_toast.clone());
        root = root.child(self.workspace_toast.clone());
        root = root.child(self.session_rename_dialog.clone());
        root = root.child(self.archive_confirm_dialog.clone());
        root = root.child(self.session_rename.clone());
        if self.settings_state.open {
            let rows = self.settings_rows(cx);
            self.settings_panel_focus.sync_rows(&rows, cx);
            let active = self
                .settings_state
                .resolved_active(rows.as_slice())
                .map(str::to_owned);
            let initial_focus = self
                .settings_panel_focus
                .initial_focus(active.as_deref())
                .clone();
            let body = self.settings_section_body(active.as_deref(), window, cx);
            let settings_sections = self.settings_sections.clone();
            root = root.child(settings_shell::render_settings_modal(
                rows.as_slice(),
            let focus_panel = self.settings_focus_pending;
            if focus_panel && self.settings_previous_focus.is_none() {
                self.settings_previous_focus = window.focused(cx);
            }
            self.settings_focus_pending = false;
            root = root.child(render_settings_panel(
                &self.settings_sections,
                &rows,
                active.as_deref(),
                &move |id, active| settings_sections.icon_glyph(id, active),
                Some(&self.settings_document),
                &self.settings_nav_scroll,
                &self.settings_options_scroll,
                body,
                f32::from(window.viewport_size().width),
                f32::from(window.viewport_size().height),
                window.is_fullscreen(),
                &self.settings_panel_focus,
                cx.global::<Catalog>().locale(),
                &self.settings_dispatch,
                cx,
            ));
            if focus_panel {
                initial_focus.focus(window);
            }
        }
        if let Some(mount) = &self.onboarding_mount {
            match mount {
                SettingsOnboardingMount::Welcome { entity, .. } => {
                    root = root.child(entity.clone());
                }
                SettingsOnboardingMount::DeepSeek { entity, .. } => {
                    root = root.child(entity.clone());
                }
            }
        }
        if drawer && self.sidebar_open {
            let width = layout::SIDEBAR_DEFAULT.min(viewport);
            root = root
                .child(
                    div()
                        .id("drawer-mask")
                        .absolute()
                        .inset_0()
                        .bg(p.alias_bg_mask_1)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar_open = false;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h_full()
                        .shadow(cx.theme().elevation_prominent(p.alias_border_l2))
                        .child(self.sidebar(width, true, window, cx)),
                );
        }
        let account_overlay = self
            .account_ui
            .update(cx, |ui, cx| ui.render_shell_overlay(window, cx));
        root.child(account_overlay)
    }
}

#[cfg(test)]
mod settings_composition_tests {
    use super::*;

    #[test]
    fn product_sections_project_the_oracle_roster_order() {
        let registry = SettingsSectionRegistry::new();
        let _registrations = register_product_settings_sections(&registry);
        let rows = registry.rows(Locale::En);
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["general", "models", "plugins", "agent-presets"]
        );
        assert_eq!(
            rows.iter().map(|row| row.order).collect::<Vec<_>>(),
            [0, 10, 15, 20]
        );
    }

    #[test]
    fn account_registration_is_conditional_and_dropped_on_sign_out() {
        let registry = SettingsSectionRegistry::new();
        let _registrations = register_product_settings_sections(&registry);
        assert!(
            !registry
                .rows(Locale::En)
                .iter()
                .any(|row| row.id == "account")
        );
        let account = register_account_settings_section(&registry);
        let rows = registry.rows(Locale::En);
        assert_eq!(rows.first().map(|row| row.id.as_str()), Some("account"));
        assert_eq!(rows.first().map(|row| row.order), Some(-10));
        drop(account);
        assert!(
            !registry
                .rows(Locale::En)
                .iter()
                .any(|row| row.id == "account")
        );
        root.child(self.shortcut_reference.clone())
    }
}

struct ShortcutTooltip {
    label: SharedString,
    keys: Vec<String>,
}

impl Render for ShortcutTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let mut root = div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(radius::SM))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .flex()
            .items_center()
            .gap(px(5.0))
            .child(self.label.clone());
        for key in &self.keys {
            root = root.child(
                div()
                    .min_w(px(18.0))
                    .h(px(18.0))
                    .px(px(4.0))
                    .rounded(px(4.0))
                    .border(px(0.5))
                    .border_color(p.alias_border_l2)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .child(key.clone()),
            );
        let channel_toast_snapshot = self.settings_desktop_channel.snapshot().clone();
        if let Some(notice) = channel_toast_snapshot.notice {
            if self.desktop_channel_notice_timer != Some(notice.sequence) {
                self.desktop_channel_notice_timer = Some(notice.sequence);
                let hold_ms = if notice.outcome == ChannelNoticeOutcome::Configuration {
                    10_000
                } else {
                    3_000
                } + 1_000;
                cx.spawn(async move |entity, cx| {
                    Timer::after(Duration::from_millis(hold_ms)).await;
                    let _ = entity.update(cx, |this, cx| {
                        this.settings_desktop_channel
                            .dismiss_notice(notice.sequence);
                        cx.notify();
                    });
                })
                .detach();
            }
        } else {
            self.desktop_channel_notice_timer = None;
        }
        if let Some(toast) = desktop_shell::views::render_desktop_channel_toast(
            &channel_toast_snapshot,
            cx.global::<Catalog>().locale(),
            &self.settings_dispatch,
            cx,
        ) {
            root = root.child(toast);
        // The release-change prompt is the shell overlay: it renders last so
        // neither the settings modal nor the drawer can cover it.
        if let Some(change) = self.host_release_tracker.change() {
            root = root.child(render_host_release_change_prompt(
                &change,
                cx.global::<Catalog>().locale(),
                &self.settings_dispatch,
                cx,
            ));
        }
        root
    }
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(radius::SM))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(self.0.clone())
    }
}

#[cfg(target_os = "macos")]
fn apply_sidebar_vibrancy_material() {
    use cocoa::appkit::{NSVisualEffectMaterial, NSVisualEffectView, NSWindow};
    use cocoa::base::id;
    use objc::{class, msg_send, sel, sel_impl};

    unsafe {
        let app: id = msg_send![class!(NSApplication), sharedApplication];
        let windows: id = msg_send![app, windows];
        let window_count: usize = msg_send![windows, count];
        for window_index in 0..window_count {
            let window: id = msg_send![windows, objectAtIndex: window_index];
            let content: id = window.contentView();
            if content.is_null() {
                continue;
            }
            let subviews: id = msg_send![content, subviews];
            let view_count: usize = msg_send![subviews, count];
            for view_index in 0..view_count {
                let view: id = msg_send![subviews, objectAtIndex: view_index];
                let is_effect_view: bool =
                    msg_send![view, isKindOfClass: class!(NSVisualEffectView)];
                if is_effect_view {
                    // gpui's generic blurred window uses Selection; Electron's
                    // `vibrancy: "sidebar"` contract requires Sidebar.
                    view.setMaterial_(NSVisualEffectMaterial::Sidebar);
                }
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn apply_sidebar_vibrancy_material() {}

fn open_main_window(runtime: Entity<ChatRuntime>, host_bridge: HostBridge, cx: &mut App) {
    let platform = Platform::current();
    let title = cx.t(ns::COMMON, "brand.localBuild");
    let options = main_window_options(cx, platform, title);
    cx.open_window(options, |window, cx| {
        cx.new(|cx| HarnessShell::new(window, cx, runtime.clone(), host_bridge.clone()))
    })
    .expect("open main window");
    apply_sidebar_vibrancy_material();
}

/// Re-execute this binary after the current process exits. A direct child
/// spawned before quit would forward to the still-running single-instance
/// owner and exit, losing the restart, so on Unix a detached shell waits for
/// this process id to disappear before exec-ing the binary again; elsewhere
/// the child is spawned directly as a best-effort fallback. All streams are
/// detached and the trampoline holds no state beyond the exit wait.
fn spawn_relaunch_trampoline() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    #[cfg(unix)]
    let spawned = {
        let script = format!(
            "while kill -0 {} 2>/dev/null; do sleep 0.2; done; exec \"$0\" \"$@\"",
            std::process::id()
        );
        std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .arg(exe.as_os_str())
            .args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    };
    #[cfg(not(unix))]
    let spawned = std::process::Command::new(exe.as_os_str())
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Err(error) = spawned {
        eprintln!("dsh-gpui: relaunch trampoline spawn failed: {error}");
    }
}

/// Focus or recreate the primary window, never during quit.
fn focus_primary_window(
    launch: &launch::Launch,
    runtime: Entity<ChatRuntime>,
    host_bridge: HostBridge,
    cx: &mut App,
) {
    if launch.is_quitting() {
        return;
    }
    match cx.windows().first().copied() {
        Some(window) => {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        None => open_main_window(runtime, host_bridge, cx),
    }
    cx.activate(true);
}

fn shell_key_bindings(command_keys: bool) -> Vec<KeyBinding> {
    let mut bindings = Vec::new();
    if command_keys {
        bindings.extend([
            KeyBinding::new("secondary-b", ToggleSidebar, None),
            KeyBinding::new("secondary-n", NewSession, None),
        ]);
    }
    bindings.extend([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
    ]);
    if command_keys {
        bindings.extend([
            KeyBinding::new("secondary-j", ToggleTerminal, None),
            KeyBinding::new("secondary-t", NewTerminal, None),
            KeyBinding::new("secondary-shift-f", ToggleFiles, None),
        ]);
    }
    bindings.push(KeyBinding::new("cmd-q", Quit, None));
    bindings
}

fn main() {
    let mut launch = match launch::Launch::claim() {
        launch::Startup::Owner(launch) => launch,
        launch::Startup::Forwarded => return,
    };
    let activations = launch.activations();
    let backend_states = launch.backend_states();
    let launch = std::rc::Rc::new(launch);
    let host_bridge = HostBridge {
        backend: launch.backend(),
        runtime: launch.runtime_handle(),
    };
    let runtime_slot: Rc<RefCell<Option<Entity<ChatRuntime>>>> = Rc::new(RefCell::new(None));
    let application = Application::new().with_assets(DshAssets::new());
    {
        let launch = launch.clone();
        application.on_open_urls(move |urls| launch.open_urls(urls));
    }
    {
        let launch = launch.clone();
        let runtime_slot = runtime_slot.clone();
        let host_bridge = host_bridge.clone();
        application.on_reopen(move |cx| {
            if cx.windows().is_empty()
                && let Some(runtime) = runtime_slot.borrow().clone()
            {
                focus_primary_window(&launch, runtime, host_bridge.clone(), cx);
            }
        });
    }
    application.run(move |cx: &mut App| {
        let runtime = cx.new(|_| ChatRuntime::default());
        *runtime_slot.borrow_mut() = Some(runtime.clone());
        let system = appearance_from_window(cx.window_appearance());
        dsh_ui_prelude::init(cx, system, Locale::detect());
        cx.bind_keys([
            KeyBinding::new("secondary-b", ToggleSidebar, None),
            KeyBinding::new("secondary-n", NewSession, None),
            KeyBinding::new("tab", FocusNext, None),
            KeyBinding::new("shift-tab", FocusPrevious, None),
            KeyBinding::new("escape", CloseDrawer, None),
            KeyBinding::new("secondary-j", ToggleTerminal, None),
            KeyBinding::new("secondary-t", NewTerminal, None),
            KeyBinding::new("secondary-shift-f", ToggleFiles, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);
        cx.bind_keys(shell_key_bindings(true));
        {
            let launch = launch.clone();
            cx.on_action(move |_: &Quit, cx| {
                let stopped = launch.quit();
                cx.spawn(async move |cx| {
                    stopped.await;
                    let _ = cx.update(|cx| cx.quit());
                })
                .detach();
            });
        }
        if let Some(mut activations) = activations {
            let launch = launch.clone();
            let runtime = runtime.clone();
            let host_bridge = host_bridge.clone();
            cx.spawn(async move |cx| {
                while activations.recv().await.is_some() {
                    let launch = launch.clone();
                    let runtime = runtime.clone();
                    let host_bridge = host_bridge.clone();
                    if cx
                        .update(|cx| focus_primary_window(&launch, runtime, host_bridge, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        if let Some(mut states) = backend_states {
            let backend = launch.backend();
            let handle = launch.runtime_handle();
            let runtime = runtime.clone();
            let (created_tx, mut created_rx) = tokio::sync::mpsc::unbounded_channel();
            let (workspace_changed_tx, mut workspace_changed_rx) =
                tokio::sync::mpsc::unbounded_channel::<()>();
            cx.spawn(async move |cx| {
                let mut connecting = false;
                loop {
                    tokio::select! {
                        state = states.recv() => {
                            let Some(state) = state else { break };
                            eprintln!("dsh-gpui: backend {state:?}");
                            if state == launch::BackendState::Ready && !connecting {
                                connecting = true;
                                let Some(backend) = backend.clone() else { continue };
                                let tx = created_tx.clone();
                                let workspace_changed_tx = workspace_changed_tx.clone();
                                handle.spawn(async move {
                                    let result = async {
                                        let (_, host) = backend.host().ok_or("backend host unavailable")?;
                                        let process = host.process().ok_or("backend process unavailable")?;
                                        let ready = process.ready().await.map_err(|e| e.to_string())?;
                                        let client = remote::HostUnaryClient::new(ready.url, ready.authentication_cookie);
                                        let workspace_remote = remote::NativeWorkspaceRemote::new(client.clone());
                                        let workspaces = Arc::new(workspace_api::ClientWorkspaceModel::new(Arc::new(workspace_remote)));
                                        let workspace_notify = workspace_changed_tx.clone();
                                        let workspace_subscription = workspaces.subscribe_owned(Arc::new(move || {
                                            let _ = workspace_notify.send(());
                                        }));
                                        let follow = remote::NativeWorkspaceFollowControl::start(client.clone(), workspaces.clone());
                                        let terminal_remote = Arc::new(remote::NativeTerminalRemote::new(client.clone()));
                                        let terminal_storage = terminal::FileKeyValueStorage::new(
                                            launch::instance_directory().join("terminal-client.json"),
                                        );
                                        let terminals = ClientTerminals::start(terminal_remote, terminal_storage);
                                        let remotes = remote::native_session_remotes(client.base_url(), client.cookie());
                                        let sessions = ClientSessions::new(remotes);
                                        sessions.refresh().await;
                                        for _ in 0..16 {
                                            let workspace_ready = matches!(workspaces.snapshot().phase, WorkspaceListPhase::Ready);
                                            let sessions_ready = matches!(sessions.list_snapshot().phase, api::SessionListPhase::Ready);
                                            if workspace_ready && sessions_ready {
                                                break;
                                            }
                                            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                                        }
                                        let mut snapshot = workspaces.snapshot();
                                        let session_list = sessions.list_snapshot();
                                        if snapshot.items.is_empty() && session_list.ids.is_empty() {
                                            let initialized = workspaces.initialize_default(None).await;
                                            if let workspace_api::RemoteResult::Err(error) = initialized {
                                                Err(format!("{}: {}", error.code, error.message))?
                                            }
                                            snapshot = workspaces.snapshot();
                                        }
                                        let target = recent_workspace_id(&snapshot.items, &session_list);
                                        let id = if let Some(target) = target {
                                            connect_workspace_session(sessions.clone(), workspaces.clone(), target, None).await?
                                            Some(connect_workspace_session(sessions.clone(), workspaces.clone(), target).await?)
                                        let (id, hint) = if let Some(target) = target {
                                            let hint = connect_workspace_session(sessions.clone(), workspaces.clone(), target).await?;
                                            (hint.session_id.clone(), Some(hint))
                                        } else {
                                            None
                                            let cwd = std::env::current_dir().ok().map(|p| p.display().to_string());
                                            let id = sessions.create(api::SessionCreateRequest {
                                                workspace_id: None,
                                                cwd,
                                                session_id: None,
                                                agent_preset: None,
                                            }).await.map_err(|e| e.to_string())?;
                                            (id, None)
                                        };
                                        Ok::<_, String>((sessions, workspaces, follow, id, terminals, client))
                                        Ok::<_, String>((sessions, workspaces, follow, id, terminals, hint))
                                        Ok::<_, String>((sessions, workspaces, follow, workspace_subscription, id, terminals))
                                    }.await;
                                    let _ = tx.send(result);
                                });
                            }
                        }
                        workspace_changed = workspace_changed_rx.recv() => {
                            if workspace_changed.is_some() {
                                let _ = runtime.update(cx, |_, cx| cx.notify());
                            }
                        }
                        created = created_rx.recv() => {
                            let Some(result) = created else { break };
                            match result {
                                Ok((sessions, workspaces, follow, id, terminals, client)) => {
                                Ok((sessions, workspaces, follow, id, terminals)) => {
                                    let mut workspace_invalidations = workspaces.invalidations();
                                    let (session_list_tx, mut session_list_invalidations) =
                                        tokio::sync::watch::channel(0_u64);
                                    let session_list_subscription = sessions.subscribe_list(Arc::new(move || {
                                        session_list_tx.send_modify(|revision| {
                                            *revision = revision.wrapping_add(1);
                                        });
                                    }));
                                    let sessions_for_runtime = sessions.clone();
                                    let terminals_for_runtime = terminals.clone();
                                Ok((sessions, workspaces, follow, id, terminals, hint)) => {
                                    let _ = runtime.update(cx, |runtime, cx| {
                                        runtime.workspaces = Some(workspaces);
                                        runtime.workspace_follow = Some(follow);
                                        runtime.session_client = Some(client);
                                        runtime.sessions = Some(sessions_for_runtime);
                                        runtime.terminals = Some(terminals_for_runtime);
                                        runtime.session_list_subscription = Some(session_list_subscription);
                                Ok((sessions, workspaces, follow, workspace_subscription, id, terminals)) => {
                                    let _ = runtime.update(cx, |runtime, cx| {
                                        runtime.workspaces = Some(workspaces);
                                        runtime.workspace_follow = Some(follow);
                                        runtime.workspace_subscription = Some(workspace_subscription);
                                        cx.notify();
                                    });
                                    let runtime_for_invalidations = runtime.clone();
                                    cx.spawn(async move |cx| {
                                        loop {
                                            let workspace_changed = workspace_invalidations.changed();
                                            let sessions_changed = session_list_invalidations.changed();
                                            tokio::pin!(workspace_changed, sessions_changed);
                                            let alive = tokio::select! {
                                                changed = &mut workspace_changed => changed.is_ok(),
                                                changed = &mut sessions_changed => changed.is_ok(),
                                            };
                                            if !alive {
                                                break;
                                            }
                                            if runtime_for_invalidations
                                                .update(cx, |_, cx| cx.notify())
                                                .is_err()
                                            {
                                                break;
                                            }
                                        }
                                    })
                                    .detach();
                                    if let Some(id) = id {
                                        let _ = cx.update(|cx| {
                                            install_session_runtime(runtime.clone(), sessions, terminals, id, cx)
                                        });
                                    }
                                    let _ = cx.update(|cx| {
                                        install_session_runtime(runtime.clone(), sessions, terminals, id, hint, cx)
                                    });
                                }
                                Err(error) => {
                                    let _ = runtime.update(cx, |runtime, cx| {
                                        runtime.error = Some(error);
                                        cx.notify();
                                    });
                                }
                            }
                        }
                    }
                }
            })
            .detach();
        }
        launch.start_backend();
        open_main_window(runtime.clone(), host_bridge.clone(), cx);
        cx.activate(true);
    });
}

#[cfg(test)]
mod permission_settings_tests {
    use super::*;

    fn preset(value: &str) -> Value {
        json!({
            "value": value,
            "name": value,
            "description": format!("{value} preset"),
        })
    }

    #[test]
    fn permission_catalog_parse_preserves_host_options_and_default() {
        let catalog = parse_permission_catalog(json!({
            "options": [preset("read-only"), preset("workspace-write"), preset("danger-full-access"), preset("auto")],
            "defaultOptions": [preset("read-only"), preset("workspace-write"), preset("danger-full-access")],
            "defaultPreset": "workspace-write",
        }))
        .expect("valid permission catalog");
        assert_eq!(catalog.session_options.len(), 4);
        assert_eq!(catalog.default_options.len(), 3);
        assert_eq!(catalog.default_preset, "workspace-write");
        assert_eq!(
            catalog.default_options[2].label(|key| match key {
                "preset.fullAccess" => Some("Full access".into()),
                _ => None,
            }),
            "Full access"
        );
    }

    #[test]
    fn permission_catalog_parse_enforces_count_and_text_budgets() {
        let mut options = Vec::new();
        for index in 0..65 {
            options.push(preset(&format!("preset-{index}")));
        }
        let error = parse_permission_catalog(json!({
            "options": options,
            "defaultOptions": [preset("read-only")],
            "defaultPreset": "read-only",
        }))
        .expect_err("option count is bounded");
        assert!(error.contains("memory budget"));

        let mut long = preset("read-only");
        long["name"] = json!("x".repeat(4097));
        let error = parse_permission_catalog(json!({
            "options": [long.clone()],
            "defaultOptions": [long],
            "defaultPreset": "read-only",
        }))
        .expect_err("long preset text is bounded");
        assert!(error.contains("memory budget"));
    }

    #[test]
    fn permission_mutation_write_carries_namespace_path_value_and_revision() {
        let args = permission_mutation_args(&PermissionMutation {
            preset: "danger-full-access".into(),
            settings_revision: Some(17),
        });
        assert_eq!(args[0], json!("permission"));
        assert_eq!(
            args[1],
            json!([{ "op": "set", "path": ["defaultPreset"], "value": "danger-full-access" }])
        );
        assert_eq!(args[2], json!(17));
mod tests {
    use super::*;

    fn session_summary(id: &str, cwd: Option<&str>) -> api::ClientSessionSummary {
        api::ClientSessionSummary {
            id: api::SessionId::new(id),
            title: None,
            display_title: id.to_owned(),
            cwd: cwd.map(str::to_owned),
            parent_id: None,
            origin: None,
            format_status: None,
            running: false,
            retained_by: HashMap::new(),
            blank: false,
            updated_at: 0,
            projection_values: None,
        }
    }

    fn session_list(summaries: Vec<api::ClientSessionSummary>) -> api::SessionListState {
        let ids = summaries.iter().map(|summary| summary.id.clone()).collect();
        let by_id = summaries
            .into_iter()
            .map(|summary| (summary.id.clone(), summary))
            .collect();
        api::SessionListState {
            ids,
            by_id,
            phase: api::SessionListPhase::Ready,
            projections_by_session: HashMap::new(),
        }
    }

    fn workspace(id: &str, path: &str, session_ids: &[&str]) -> workspace_api::WorkspaceView {
        workspace_api::WorkspaceView {
            workspace_id: id.to_owned(),
            path: path.to_owned(),
            title: id.to_owned(),
            session_ids: session_ids.iter().map(|id| (*id).to_owned()).collect(),
            created_at: "2026-01-01T00:00:00Z".to_owned(),
            updated_at: "2026-01-01T00:00:00Z".to_owned(),
        }
    }

    fn workspace_snapshot(
        items: Vec<workspace_api::WorkspaceView>,
    ) -> workspace_api::WorkspaceSnapshot {
        workspace_api::WorkspaceSnapshot {
            items,
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
            state: workspace_api::WorkspaceLoadState::Idle,
            phase: workspace_api::WorkspaceListPhase::Ready,
            error: None,
        }
    }

    #[test]
    fn file_workspace_target_prefers_session_cwd_over_registered_membership() {
        let session_id = api::SessionId::new("session-a");
        let sessions = session_list(vec![session_summary("session-a", Some("/elsewhere"))]);
        let snapshot = workspace_snapshot(vec![workspace(
            "workspace-a",
            "/workspace-a",
            &["session-a"],
        )]);

        assert_eq!(
            file_workspace_target_for_session(Some(&snapshot), &sessions, Some(&session_id)),
            FileWorkspaceTarget::Rooted {
                key: "cwd:/elsewhere".to_owned(),
                path: "/elsewhere".to_owned(),
            }
        );
    }

    #[test]
    fn file_workspace_target_uses_registered_membership_without_session_cwd() {
        let session_id = api::SessionId::new("session-a");
        let sessions = session_list(vec![session_summary("session-a", None)]);
        let snapshot = workspace_snapshot(vec![workspace(
            "workspace-a",
            "/workspace-a",
            &["session-a"],
        )]);

        assert_eq!(
            file_workspace_target_for_session(Some(&snapshot), &sessions, Some(&session_id)),
            FileWorkspaceTarget::Rooted {
                key: "workspace:workspace-a".to_owned(),
                path: "/workspace-a".to_owned(),
            }
        );
    }

    #[test]
    fn file_workspace_target_uses_matching_workspace_for_unattached_cwd() {
        let session_id = api::SessionId::new("session-a");
        let sessions = session_list(vec![session_summary("session-a", Some("/workspace-a"))]);
        let snapshot = workspace_snapshot(vec![workspace("workspace-a", "/workspace-a", &[])]);

        assert_eq!(
            file_workspace_target_for_session(Some(&snapshot), &sessions, Some(&session_id)),
            FileWorkspaceTarget::Rooted {
                key: "workspace:workspace-a".to_owned(),
                path: "/workspace-a".to_owned(),
            }
        );
    }

    #[test]
    fn file_workspace_target_follows_session_cwd_outside_the_registry() {
        let session_id = api::SessionId::new("session-a");
        let sessions = session_list(vec![session_summary("session-a", Some("/session-cwd"))]);
        let snapshot = workspace_snapshot(vec![workspace("workspace-a", "/workspace-a", &[])]);

        assert_eq!(
            file_workspace_target_for_session(Some(&snapshot), &sessions, Some(&session_id)),
            FileWorkspaceTarget::Rooted {
                key: "cwd:/session-cwd".to_owned(),
                path: "/session-cwd".to_owned(),
            }
        );
    }

    #[test]
    fn file_workspace_target_prefers_projected_working_directory() {
        let session_id = api::SessionId::new("session-a");
        let mut sessions = session_list(vec![session_summary("session-a", Some("/original-cwd"))]);
        let mut values = BTreeMap::new();
        values.insert(
            "workingDirectory".to_owned(),
            serde_json::Value::String("/current-cwd".to_owned()),
        );
        sessions.projections_by_session.insert(
            session_id.clone(),
            api::SessionProjectionSnapshot {
                values,
                state: api::ProjectionLoadState::Ready,
                error: None,
            },
        );
        let snapshot = workspace_snapshot(Vec::new());

        assert_eq!(
            file_workspace_target_for_session(Some(&snapshot), &sessions, Some(&session_id)),
            FileWorkspaceTarget::Rooted {
                key: "cwd:/current-cwd".to_owned(),
                path: "/current-cwd".to_owned(),
            }
        );
    }

    #[test]
    fn file_workspace_target_waits_for_an_unknown_session_catalog_row() {
        let session_id = api::SessionId::new("session-a");
        let sessions = session_list(Vec::new());
        let snapshot = workspace_snapshot(Vec::new());

        assert_eq!(
            file_workspace_target_for_session(Some(&snapshot), &sessions, Some(&session_id)),
            FileWorkspaceTarget::Unresolved
        );
    }

    #[test]
    fn file_workspace_target_uses_manual_fallback_without_session_cwd() {
        let session_id = api::SessionId::new("session-a");
        let sessions = session_list(vec![session_summary("session-a", None)]);
        let snapshot = workspace_snapshot(Vec::new());

        assert_eq!(
            file_workspace_target_for_session(Some(&snapshot), &sessions, None),
            FileWorkspaceTarget::Manual
        );
        assert_eq!(
            file_workspace_target_for_session(Some(&snapshot), &sessions, Some(&session_id)),
            FileWorkspaceTarget::Manual
        );
    }

    #[test]
    fn file_workspace_target_uses_creation_hint_before_membership_arrives() {
        let session_id = api::SessionId::new("session-a");
        let sessions = session_list(vec![session_summary("session-a", None)]);
        let snapshot = workspace_snapshot(Vec::new());
        let hint = WorkspaceSessionHint {
            session_id: session_id.clone(),
            workspace_id: "workspace-a".to_owned(),
            path: "/workspace-a".to_owned(),
        };

        assert_eq!(
            file_workspace_target_with_hint(
                Some(&hint),
                Some(&snapshot),
                &sessions,
                Some(&session_id),
            ),
            FileWorkspaceTarget::Rooted {
                key: "workspace:workspace-a".to_owned(),
                path: "/workspace-a".to_owned(),
            }
        );
    }

    #[test]
    fn file_workspace_target_hint_yields_to_session_cwd() {
        let session_id = api::SessionId::new("session-a");
        let sessions = session_list(vec![session_summary("session-a", Some("/current-cwd"))]);
        let snapshot = workspace_snapshot(Vec::new());
        let hint = WorkspaceSessionHint {
            session_id: session_id.clone(),
            workspace_id: "workspace-a".to_owned(),
            path: "/workspace-a".to_owned(),
        };

        assert_eq!(
            file_workspace_target_with_hint(
                Some(&hint),
                Some(&snapshot),
                &sessions,
                Some(&session_id),
            ),
            FileWorkspaceTarget::Rooted {
                key: "cwd:/current-cwd".to_owned(),
                path: "/current-cwd".to_owned(),
            }
        );
    }
}
