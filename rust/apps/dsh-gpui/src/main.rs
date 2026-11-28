//! Native GPUI shell for DeepSeek Harness: AppFrame columns, sidebar, conversation and composer.

mod launch;
mod models_host;
mod plugin_manager;
mod remote;
mod resilience;
mod settings_integrations;
mod terminal;
mod workspace_files;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use dsh_api_session_controller::units::u003::{
    self as api, BeginSubmissionInput, ClientSessions, PromptMode, SessionReference, SessionTarget,
};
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
use dsh_client_ui_agent_preset::units::u154a::{
    AgentPresetCopy, AgentPresetSectionView, SectionActions,
};
use dsh_client_ui_agent_preset::units::u154b::remote::AgentPresetsRemote as _;
use dsh_client_ui_agent_preset::units::u154b::{
    AgentPresetSectionController, ConfigFormStatus, PresetFormSnapshot,
    SnapshotStore as AgentPresetSnapshotStore, section_store::BlankSessionSync,
};
use dsh_client_ui_chat::browser::{
    BrowserEvent, BrowserTranscriptAssembler, BrowserTranscriptRow, BrowserTranscriptSnapshot,
};
use dsh_client_ui_chat::units::u115a::settings::{
    CHAT_SETTINGS_NAMESPACE, ChatSettings, PerformanceUsageMode,
};
use dsh_client_ui_chat::units::u115a::stats_pills::{
    ComposerStatsOpen, StatsPillDispatch, WindowStats, activity_pill_model,
    apply_stats_pill_gesture, derive_stats_from_browser_rows, render_stats_pills,
    select_session_stats, select_token_usage, usage_pill_model,
};
use dsh_client_ui_chat::units::u115a::transcript::{
    Row, TurnTailInteraction, browser_rows_tail_within_at, enforce_row_budget,
    merge_turn_tail_rows, render_row, retain_rows_tail_within, scale_turn_tail_rows_for_browser,
};
use dsh_client_ui_chat::units::u116b::turn_tail::{TurnTailViewModel, assistant_text};
use dsh_client_ui_chat::units::u116c::framework::{SessionEventLike, SurfaceOp};
use dsh_client_ui_chat::units::u116c::turn_tail::transcript_tail_rows;
use dsh_client_ui_chat::units::u120a::fork_at_plan;
use dsh_client_ui_conversation::units::u117a::assembler::{
    ConversationAssembler, ConversationSnapshot, Event,
};
use dsh_client_ui_conversation::units::u117a::records::{ConversationNode, content_text};
use dsh_client_ui_conversation::units::u117c::context_meter::{
    ContextMeterDispatch, ContextMeterGesture,
};
use dsh_client_ui_conversation::units::u117c::{ContextMeterState, render_context_meter};
use dsh_client_ui_conversation::units::u121c::{select_context_breakdown, select_context_pressure};
use dsh_client_ui_directory_picker_native::units::u134c::LocalDirectoryPicker;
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
use dsh_client_ui_permission_presets::units::u147b::copy as permission_copy;
use dsh_client_ui_plugin_manager::units::u153b::presentation::translate as plugin_copy;
use dsh_client_ui_reference::units::u147c::{Kind as ReferenceKind, format_mention, next_mention};
use dsh_client_ui_schedule::units::u148a::copy::ScheduleCopy;
use dsh_client_ui_settings_account::units::u152b::{
    AccountUi, Balance as AccountBalanceUi, Command as AccountCommand,
    Identity as AccountIdentityUi, Phase as AccountPhaseUi, Profile as AccountProfileUi,
    Query as AccountQuery, SignOutImpact, Snapshot as AccountSnapshotUi, Wallet as AccountWalletUi,
};
use dsh_client_ui_settings_account::units::u152c::locales::copy as account_copy;
use dsh_client_ui_settings_general::units::u158a::{
    self as settings_shell, ConnectionIndicatorState, DesktopUpdateView, SettingsDocumentState,
    SettingsOnboardingRegistry, SettingsSectionRow, SettingsShellState,
    blank_hero_onboarding_active,
};
use dsh_client_ui_settings_models::units::u155b::ModelsCopy;
use dsh_client_ui_settings_models::units::u155c::{
    ModelsSettingsSection, ModelsSettingsStore, ModelsStatus, NativeDeepSeekOnboarding,
};
use dsh_client_ui_settings_session_log::units::u152c::locales::copy as session_log_copy;
use dsh_client_ui_sidebar::units::u168a::{
    self as sidebar_shell, SidebarAction, SidebarPanelMetadata, SidebarState,
};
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
    TerminalPhase, TerminalProcessState, TerminalScrollFollow, TerminalStatus, fit_grid,
    status_locale_key, terminal_copy, terminal_row_styled_text, terminal_status,
    terminal_visible_rows,
};
use dsh_client_ui_theme::units::u138a::locales::t as theme_copy;
use dsh_client_ui_workflow_run::units::u156c::{SessionId, SubagentAddress, WorkflowRunPanel};
use dsh_client_ui_workspace::units::u163a::locales::workspace_copy;
use dsh_client_ui_workspace::units::u163a::model as ui_workspace_model;
use dsh_client_ui_workspace::units::u163a::stores::{
    WorkspaceViewStore, pin_order_accounts, pin_order_source,
};
use dsh_client_ui_workspace::units::u163a::tree::SessionRowState;
use dsh_client_ui_workspace::units::u163b::contract::{
    SessionArchiveConfirmRequest, SessionRenameTarget,
};
use dsh_client_ui_workspace::units::u163c::{
    ArchiveConfirmEvent, SessionArchiveConfirmEntity, SessionArchiveConfirmView,
    SessionRenameEntity, SessionRenameEvent, SessionRenameView,
};
use dsh_client_ui_workspace::units::u165c::{
    BrowserSnapshot as WorkspaceBrowserSnapshot, WorkspaceBrowser, WorkspaceBrowserEvent,
    ordering::{
        OrderingInputs, active_session_orders, ordered_flat_sessions, ordered_ungrouped_sessions,
        ordered_workspace_sessions, ungrouped_member_ids,
    },
};
use dsh_client_web::units::u143c::{
    BrowserActivationReport, SETTINGS_SECTIONS_SLOT, SettingsSectionContribution,
    activate_static_settings_manifest,
};
use dsh_host::supervisor::{BackendController, ProcessBackend};
use dsh_ui_prelude::components::{icon_button, list_scroll_area, scroll_area, truncated};
use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::gpui::{
    self, App, Application, ClipboardItem, Context, Div, Entity, ExternalPaths, FocusHandle,
    Focusable, FontWeight, KeyBinding, KeyDownEvent, ListAlignment, ListState, MouseButton,
    ScrollHandle, SharedString, Subscription, Timer, Window, actions, div, linear_color_stop,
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
use models_host::NativeModelsHost;
use resilience::ResidencyLimits;
use serde_json::{Value, json};
use settings_integrations::{NativeAgentPresetsRemote, NativeSettingsUpdateRemote};
use terminal::TerminalPresentation;
use workspace_files::{
    BINARY_PREVIEW_BYTES, FileOperationKind, WorkspaceBackend, available_open_apps,
    open_target_path,
};

struct TerminalScrollState {
    handle: ScrollHandle,
    follow: TerminalScrollFollow,
}

impl Default for TerminalScrollState {
    fn default() -> Self {
        Self {
            handle: ScrollHandle::new(),
            follow: TerminalScrollFollow::default(),
        }
    }
}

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

const MAX_RESIDENT_TURN_TAILS: usize = 256;

#[derive(Default)]
struct ChatRuntime {
    assembler: BrowserTranscriptAssembler,
    entries: Vec<api::SessionEventLikeEntry>,
    session: Option<std::sync::Arc<api::Session>>,
    sessions: Option<std::sync::Arc<ClientSessions>>,
    workspaces: Option<Arc<ClientWorkspaceModel>>,
    workspace_follow: Option<remote::NativeWorkspaceFollowControl>,
    session_control: Option<remote::NativeSessionControl>,
    active_session_id: Option<api::SessionId>,
    reference: Option<SessionReference>,
    terminals: Option<Arc<ClientTerminals>>,
    session_runtime_generation: u64,
    session_install_task: Option<gpui::Task<()>>,
    session_poll_task: Option<gpui::Task<()>>,
    error: Option<String>,
    revision: u64,
    /// Host-pushed projection frames (`sessionStats`, `tokenUsage`,
    /// `contextPressure`, `contextBreakdown`); values are small wire JSON.
    projection_values: BTreeMap<String, Value>,
    /// Window-scoped statistics fallback recomputed with the assembler; the
    /// whole-log `sessionStats` projection supersedes it when served.
    fallback_stats: WindowStats,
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

impl ChatRuntime {
    fn snapshot(&self) -> BrowserTranscriptSnapshot {
        let running = self
            .session
            .as_ref()
            .map(|session| session.snapshot().running)
            .unwrap_or_else(|| self.assembler.event_running());
        self.assembler.snapshot_with_running(running)
    }

    fn rebuild(&mut self) {
        self.assembler
            .replace(self.entries.iter().map(runtime_event));
        let snapshot = self.snapshot();
        self.fallback_stats = derive_stats_from_browser_rows(&snapshot.rows);
    }

    fn replace_entries(&mut self, entries: Vec<api::SessionEventLikeEntry>) {
        self.entries = entries;
        self.rebuild();
        self.revision = self.revision.saturating_add(1);
    }

    fn central_events(&self) -> Vec<CentralEvent> {
        self.entries.iter().map(runtime_central_event).collect()
    }

    /// Durable events in the exact shape consumed by the turn-tail accounting
    /// bridge. Transient live chunks are presentation overlays and carry no
    /// settled usage evidence.
    fn turn_tail_events(&self) -> Vec<SessionEventLike> {
        self.entries
            .iter()
            .filter_map(|entry| {
                let event = entry.as_event()?;
                Some(SessionEventLike {
                    event_type: event.event_type.clone(),
                    seq: event.seq.max(0) as u64,
                    time: event.time.max(0) as u64,
                    data: event.data.clone(),
                    surface_op: event
                        .surface_op
                        .clone()
                        .and_then(|op| serde_json::from_value::<SurfaceOp>(op).ok()),
                })
            })
            .collect()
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

/// Projection keys the composer dock and context meter consume. The frame
/// only ever holds these few small wire values, so polling stays bounded.
const COMPOSER_PROJECTION_KEYS: [&str; 4] = [
    "sessionStats",
    "tokenUsage",
    "contextPressure",
    "contextBreakdown",
];

fn composer_projection_frame(
    store: &dsh_api_session_controller::units::u003::ProjectionValueStore,
) -> BTreeMap<String, Value> {
    COMPOSER_PROJECTION_KEYS
        .iter()
        .filter_map(|key| store.get(key).map(|value| ((*key).to_owned(), value)))
        .collect()
}

fn install_session_runtime(
    runtime_entity: Entity<ChatRuntime>,
    sessions: std::sync::Arc<ClientSessions>,
    terminals: Arc<ClientTerminals>,
    session_id: api::SessionId,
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
    let entity = runtime_entity.clone();
    let generation = entity.update(cx, |runtime, cx| {
        runtime.session_runtime_generation = runtime.session_runtime_generation.saturating_add(1);
        let generation = runtime.session_runtime_generation;
        runtime.session_install_task = None;
        runtime.session_poll_task = None;
        runtime.active_session_id = Some(session_id.clone());
        cx.notify();
        generation
    });
    let weak = runtime_entity.downgrade();
    let install_task = cx.spawn(async move |cx| match reference.ready().await {
        Ok(binding) => {
            let source = binding.event_source.clone();
            let initial = source.snapshot();
            let initial_revision = initial.revision;
            let initial_entries = initial.entries;
            let projections = binding.session.projections.clone();
            let initial_projections = composer_projection_frame(&projections);
            let committed = weak
                .update(cx, |runtime, cx| {
                    if runtime.session_runtime_generation != generation {
                        return false;
                    }
                    runtime.reference = Some(reference);
                    runtime.session = Some(binding.session.clone());
                    runtime.sessions = Some(sessions.clone());
                    runtime.terminals = Some(terminals.clone());
                    runtime.projection_values = initial_projections;
                    runtime.replace_entries(initial_entries);
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !committed {
                return;
            }
            let source = binding.event_source.clone();
            let weak_poll = weak.clone();
            let poll_task = cx.spawn(async move |cx| {
                let mut revision = initial_revision;
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(100))
                        .await;
                    let window = source.snapshot();
                    let entries_changed = window.revision != revision;
                    let frame = composer_projection_frame(&projections);
                    let current = weak_poll
                        .update(cx, |runtime, cx| {
                            if runtime.session_runtime_generation != generation {
                                return false;
                            }
                            let mut dirty = false;
                            if entries_changed {
                                revision = window.revision;
                                runtime.replace_entries(window.entries.clone());
                                dirty = true;
                            }
                            if frame != runtime.projection_values {
                                runtime.projection_values = frame;
                                dirty = true;
                            }
                            if dirty {
                                cx.notify();
                            }
                            true
                        })
                        .unwrap_or(false);
                    if !current {
                        break;
                    }
                }
            });
            let _ = weak.update(cx, |runtime, _| {
                if runtime.session_runtime_generation == generation {
                    runtime.session_poll_task = Some(poll_task);
                }
            });
        }
        Err(error) => {
            let _ = weak.update(cx, |runtime, cx| {
                if runtime.session_runtime_generation == generation {
                    runtime.error = Some(error);
                    cx.notify();
                }
            });
        }
    });
    entity.update(cx, |runtime, _| {
        if runtime.session_runtime_generation == generation {
            runtime.session_install_task = Some(install_task);
        }
    });
}

fn ui_session_list(list: &api::SessionListState) -> ui_workspace_model::SessionListState {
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
                    retained_by: summary.retained_by.clone(),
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
                            entry.get("id").and_then(Value::as_str).map(|id| {
                                ui_workspace_model::SubagentCatalogEntry { id: id.to_owned() }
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

fn workspace_browser_snapshot(
    session_list: &api::SessionListState,
    workspace_snapshot: Option<&workspace_api::WorkspaceSnapshot>,
    view_store: &WorkspaceViewStore,
    wide: bool,
    search_result_limit: usize,
    search_request: u64,
) -> WorkspaceBrowserSnapshot {
    let view_state = view_store.state();
    let workspace_phase_ready =
        workspace_snapshot.is_some_and(|snapshot| snapshot.phase == WorkspaceListPhase::Ready);
    let workspace_ready = workspace_snapshot.is_some_and(|snapshot| {
        snapshot.phase == WorkspaceListPhase::Ready
            && snapshot.state != workspace_api::WorkspaceLoadState::Loading
    });
    WorkspaceBrowserSnapshot {
        wide,
        panel_active: false,
        list: ui_session_list(session_list),
        statuses: ui_workspace_model::SessionStatuses::new(),
        workspaces: workspace_snapshot
            .map(ui_workspace_views)
            .unwrap_or_default(),
        workspace_ready,
        workspace_phase_ready,
        archived_session_ids: workspace_snapshot
            .map(|snapshot| snapshot.archived_session_ids.clone())
            .unwrap_or_default(),
        pinned_session_ids: workspace_snapshot
            .map(|snapshot| snapshot.pinned_session_ids.clone())
            .unwrap_or_default(),
        group_by: view_state.group_by,
        order_by: view_state.order_by,
        archived_filter: view_state.archived_filter,
        group_expansion: view_state.group_expansion.clone(),
        session_order_by_account: view_state.session_order_by_account.clone(),
        directory_flow_available: true,
        search_result_limit,
        search_request,
        home: std::env::var("HOME").ok(),
        search_shortcut_keys: None,
        add_shortcut_keys: None,
    }
}

fn archive_activity_from_failure(
    error: &workspace_api::RemoteFailure,
) -> Option<Vec<dsh_client_ui_workspace::units::u163b::contract::SessionActivity>> {
    let families: Vec<workspace_api::SessionActivity> =
        serde_json::from_value(error.details.get("activity")?.clone()).ok()?;
    Some(
        families
            .into_iter()
            .map(
                |family| dsh_client_ui_workspace::units::u163b::contract::SessionActivity {
                    kind: family.kind,
                    items: family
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
                },
            )
            .collect(),
    )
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
) -> Result<api::SessionId, String> {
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
        summary.blank
            && summary.cwd.as_deref() == Some(workspace.path.as_str())
            && workspace
                .session_ids
                .iter()
                .any(|member| member == id.as_str())
            && !workspace_snapshot
                .archived_session_ids
                .iter()
                .any(|archived| archived == id.as_str())
    });
    sessions
        .create(api::SessionCreateRequest {
            workspace_id: Some(api::WorkspaceId::new(workspace.workspace_id)),
            cwd: None,
            session_id: blank.cloned(),
            agent_preset: None,
        })
        .await
        .map_err(|error| error.to_string())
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
    let cwd = sessions.by_id.get(session_id)?.cwd.as_deref()?;
    workspace_snapshot
        .items
        .iter()
        .find(|workspace| workspace.path == cwd)
        .map(|workspace| (workspace.workspace_id.clone(), workspace.path.clone()))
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

impl HostBridge {
    /// Forward Host Remote events over the multiplexed websocket. The plugin
    /// lifecycle surface depends on change and install-progress notifications;
    /// without this stream it can only render the initial snapshot.
    fn spawn_events_stream(&self, events: mpsc::Sender<HostEvent>) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.runtime.spawn(async move {
            let Some((_, process_backend)) = backend.host() else {
                return;
            };
            let Some(process) = process_backend.process() else {
                return;
            };
            let mut ready_receiver = process.ready_receiver();
            let ready = match ready_receiver.wait_for(Option::is_some).await {
                Ok(guard) => match guard.clone() {
                    Some(Ok(ready)) => ready,
                    _ => return,
                },
                Err(_) => return,
            };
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
                .body(());
            let Ok(request) = request else {
                return;
            };
            let Ok((socket, _)) = tokio_tungstenite::connect_async(request).await else {
                return;
            };
            let (mut writer, mut reader) = socket.split();
            let open = json!({
                "type": "open",
                "streamId": uuid::Uuid::new_v4().to_string(),
                "endpoint": "$events",
                "payload": { "args": {} },
            });
            if writer
                .send(tokio_tungstenite::tungstenite::Message::Text(
                    open.to_string().into(),
                ))
                .await
                .is_err()
            {
                return;
            }
            while let Some(message) = reader.next().await {
                let Ok(tokio_tungstenite::tungstenite::Message::Text(text)) = message else {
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
                let _ = events.send(HostEvent {
                    method: "$events",
                    result: Ok(json!({
                        "event": value.get("event").cloned().unwrap_or(Value::Null),
                        "args": value.get("args").cloned().unwrap_or(Value::Null),
                    })),
                });
            }
        });
    }

    /// Invoke one generated Remote whose wire arguments are already the exact
    /// plain-object `args` payload required by the gateway.
    pub(crate) fn spawn_rpc_object(
        &self,
        method: &'static str,
        args: Value,
        events: mpsc::Sender<HostEvent>,
    ) {
        let Some(backend) = self.backend.clone() else {
            let _ = events.send(HostEvent {
                method,
                result: Err("desktop backend is unavailable".into()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = host_rpc_object_typed(&backend, method, args)
                .await
                .map_err(|error| error.message);
            let _ = events.send(HostEvent { method, result });
        });
    }

    /// Object-shaped generated-Remote call bridged into a local future.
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
            .spawn(async move { host_rpc_object_typed(&backend, method, args).await });
        async move {
            task.await
                .map_err(|error| HostRpcError::transport(format!("Host task failed: {error}")))?
        }
        .boxed_local()
    }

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

async fn host_rpc(
    backend: &Arc<BackendController<ProcessBackend>>,
    method: &str,
    args: Vec<Value>,
) -> Result<Value, String> {
    host_rpc_typed(backend, method, args)
        .await
        .map_err(|error| error.message)
}

pub(crate) async fn host_ready(
    backend: &Arc<BackendController<ProcessBackend>>,
) -> Result<dsh_host::supervisor::HostReady, HostRpcError> {
    let (_, process_backend) = backend
        .host()
        .ok_or_else(|| HostRpcError::transport("desktop backend is not ready"))?;
    let process = process_backend
        .process()
        .ok_or_else(|| HostRpcError::transport("desktop host process is not ready"))?;
    let mut ready_receiver = process.ready_receiver();
    ready_receiver
        .wait_for(Option::is_some)
        .await
        .map_err(|_| HostRpcError::transport("desktop host readiness channel closed"))?
        .clone()
        .expect("ready receiver settled")
        .map_err(|error| HostRpcError::transport(error.to_string()))
}

pub(crate) async fn host_rpc_typed(
    backend: &Arc<BackendController<ProcessBackend>>,
    method: &str,
    args: Vec<Value>,
) -> Result<Value, HostRpcError> {
    host_rpc_object_typed(backend, method, json!(args)).await
}

/// Invoke one generated Remote with its exact object-shaped wire arguments.
pub(crate) async fn host_rpc_object_typed(
    backend: &Arc<BackendController<ProcessBackend>>,
    method: &str,
    args: Value,
) -> Result<Value, HostRpcError> {
    let ready = host_ready(backend).await?;
    let url = format!(
        "{}/api/{method}",
        ready.url.trim_end_matches('/'),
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
        .header(reqwest::header::COOKIE, ready.authentication_cookie)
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

struct FileOperationState {
    kind: FileOperationKind,
    target: String,
    draft: String,
}

struct HarnessShell {
    sidebar_open: bool,
    sidebar_state: SidebarState,
    sidebar_panels: Vec<SidebarPanelMetadata>,
    sidebar_dispatch: sidebar_shell::Dispatch,
    settings_state: SettingsShellState,
    settings_onboarding_registry: SettingsOnboardingRegistry,
    deepseek_onboarding: Option<(Entity<NativeDeepSeekOnboarding>, Subscription)>,
    settings_document: SettingsDocumentState,
    settings_desktop_update: DesktopUpdateView,
    settings_nav_scroll: ScrollHandle,
    settings_options_scroll: ScrollHandle,
    settings_dispatch: settings_shell::Dispatch,
    host_bridge: HostBridge,
    host_events: mpsc::Sender<HostEvent>,
    settings_values: BTreeMap<String, Value>,
    settings_loading: bool,
    settings_writable: bool,
    settings_error: Option<String>,
    models_store: Arc<ModelsSettingsStore>,
    models_section: Entity<ModelsSettingsSection>,
    models_host: Arc<NativeModelsHost>,
    models_model_host: Rc<NativeModelsHost>,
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
    plugin_bundles: Option<Value>,
    plugin_manager_surface: Entity<plugin_manager::PluginManagerSurface>,
    connection_indicator: Option<ConnectionIndicatorState>,
    developer_tools: bool,
    session_log_upload: bool,
    sidebar_width: f32,
    last_viewport: f32,
    composer: Entity<ComposerInput>,
    workspace_browser: Entity<WorkspaceBrowser>,
    session_rename: SessionRenameEntity,
    archive_confirm: SessionArchiveConfirmEntity,
    right_sidebar: Entity<SidebarRightView>,
    workspace_snapshot: WorkspaceBrowserSnapshot,
    workspace_view_store: WorkspaceViewStore,
    workspace_dirty: bool,
    workspace_search_request: u64,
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
    terminal_scrolls: HashMap<(String, String), TerminalScrollState>,
    terminal_pump_started: bool,
    runtime: Entity<ChatRuntime>,
    runtime_revision: u64,
    usage_open_turns: BTreeSet<u32>,
    copied_turn: Option<(u32, u64)>,
    clock_now_ms: i64,
    transcript_list: ListState,
    transcript_limits: ResidencyLimits,
    stats_open: ComposerStatsOpen,
    context_meter_open: bool,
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
    file_workspace_key: Option<String>,
    file_workspace_generation: u64,
    workspace_error: Option<String>,
    workspace_truncated: bool,
    workspace_status: Option<String>,
    base_entries: Vec<WorkspaceEntry>,
    files_query: String,
    loaded_dirs: BTreeSet<String>,
    scan_generation: u64,
    search_generation: u64,
    document_generation: u64,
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
    _subscriptions: Vec<Subscription>,
}

impl HarnessShell {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        runtime: Entity<ChatRuntime>,
        host_bridge: HostBridge,
    ) -> Self {
        let runtime_handle = host_bridge.runtime.clone();
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            let system = appearance_from_window(window.appearance());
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
        let locale = cx.global::<Catalog>().locale();
        let workspace_snapshot = WorkspaceBrowserSnapshot {
            wide: true,
            directory_flow_available: true,
            search_result_limit: api::SESSION_SEARCH_RESULT_LIMIT,
            home: std::env::var("HOME").ok(),
            ..WorkspaceBrowserSnapshot::default()
        };
        let workspace_browser = cx.new(|cx| WorkspaceBrowser::new(workspace_snapshot.clone(), cx));
        let workspace_copy = workspace_copy(locale);
        let session_rename = cx.new(|cx| SessionRenameView::new(workspace_copy, cx));
        let archive_confirm = cx.new(|cx| SessionArchiveConfirmView::new(workspace_copy, cx));
        let mut right_controller = SidebarRightController::new("local-session");
        right_controller.hide();
        let right_sidebar = cx.new(|_| SidebarRightView::new(right_controller));
        let runtime_subscription = cx.observe(&runtime, |_, _, cx| cx.notify());
        let terminal_shutdown = cx.on_app_quit(|this, _| {
            for presentation in this.terminal_presentations.values_mut() {
                presentation.unmount();
            }
            async move {}
        });
        let session_rename_events =
            cx.subscribe(&session_rename, |this, _, event, cx| match event {
                SessionRenameEvent::RenameRequested { session_id, title } => {
                    this.rename_session_row(session_id.clone(), title.clone(), cx);
                }
                SessionRenameEvent::Settled => {
                    this.session_rename.update(cx, |view, cx| view.settle(cx));
                }
            });
        let archive_confirm_events =
            cx.subscribe(&archive_confirm, |this, _, event, cx| match event {
                ArchiveConfirmEvent::StopAndArchiveRequested { session_id } => {
                    this.archive_session_row(session_id.clone(), true, cx);
                }
                ArchiveConfirmEvent::Settled => {
                    this.archive_confirm.update(cx, |view, cx| view.settle(cx));
                }
            });
        let workspace_events = cx.subscribe(&workspace_browser, |this, _, event, cx| match event {
            WorkspaceBrowserEvent::OpenSession(session) => {
                this.select_workspace_session(session, cx);
            }
            WorkspaceBrowserEvent::NotifyArchivedNotOpenable => {
                this.notify_archived_not_openable(cx);
            }
            WorkspaceBrowserEvent::SetGroupExpanded { key, expanded } => {
                this.set_workspace_group_expanded(key, *expanded, cx);
            }
            WorkspaceBrowserEvent::SetSessionOrder { account_key, order } => {
                let initial = this.active_workspace_session_orders(cx);
                this.workspace_view_store.set_session_order(
                    account_key.clone(),
                    order.clone(),
                    &initial,
                );
                this.publish_workspace_snapshot(cx);
            }
            WorkspaceBrowserEvent::InsertWorkspaceBefore {
                workspace_id,
                anchor,
            } => {
                this.insert_workspace_before(workspace_id.clone(), anchor.clone(), cx);
            }
            WorkspaceBrowserEvent::StartSession(workspace_id) => {
                this.start_workspace_session(workspace_id.clone(), cx);
            }
            WorkspaceBrowserEvent::RequestSearch => {
                this.workspace_search_request = this.workspace_search_request.wrapping_add(1);
                this.publish_workspace_snapshot(cx);
            }
            WorkspaceBrowserEvent::RequestAddWorkspace => this.add_workspace(cx),
            WorkspaceBrowserEvent::CloseAddWorkspace => {}
            WorkspaceBrowserEvent::ExpandSidebar => {
                this.sidebar_open = true;
                this.sidebar_state.collapsed = false;
                cx.notify();
            }
            WorkspaceBrowserEvent::RemoteSearchRequested(query) => {
                this.search_workspace_sessions_remote(query.clone(), cx);
            }
            WorkspaceBrowserEvent::UnarchiveSession(session_id) => {
                this.unarchive_session_row(session_id.clone(), cx);
            }
            WorkspaceBrowserEvent::ArchiveSession(session_id) => {
                this.archive_session_row(session_id.clone(), false, cx);
            }
            WorkspaceBrowserEvent::PinSession(session_id) => {
                this.pin_session_row(session_id.clone(), true, cx);
            }
            WorkspaceBrowserEvent::UnpinSession(session_id) => {
                this.pin_session_row(session_id.clone(), false, cx);
            }
            WorkspaceBrowserEvent::RenameSessionRequest {
                session_id,
                current_title,
            } => {
                this.open_session_rename(session_id.clone(), current_title.clone(), cx);
            }
            WorkspaceBrowserEvent::SetGroupBy(mode) => {
                if this.workspace_view_store.state().group_by != *mode {
                    this.workspace_view_store.set_group_by(*mode);
                    this.publish_workspace_snapshot(cx);
                }
            }
            WorkspaceBrowserEvent::SetOrderBy(mode) => {
                if this.workspace_view_store.state().order_by != *mode {
                    let initial = this.active_workspace_session_orders(cx);
                    this.workspace_view_store.set_order_by(*mode, &initial);
                    this.publish_workspace_snapshot(cx);
                }
            }
            WorkspaceBrowserEvent::SetArchivedFilter(filter) => {
                if this.workspace_view_store.state().archived_filter != *filter {
                    this.workspace_view_store.set_archived_filter(*filter);
                    this.publish_workspace_snapshot(cx);
                }
            }
            WorkspaceBrowserEvent::RetainAccountKeys(keys) => {
                this.retain_workspace_account_keys(keys, cx);
            }
            WorkspaceBrowserEvent::SyncSessionOrders(orders) => {
                this.workspace_view_store.sync_session_orders(orders);
                this.publish_workspace_snapshot(cx);
            }
        });
        let registry = DefinitionRegistry::new();
        let central_effects = register_central_definitions(&registry)
            .expect("central workflow definitions register once");
        let central_engine = CentralConversationEngine::new(registry);

        let entity = cx.entity();
        let sidebar_entity = entity.clone();
        let sidebar_dispatch: sidebar_shell::Dispatch = Rc::new(move |action, _window, cx| {
            let _ = sidebar_entity.update(cx, |this, cx| this.handle_sidebar_action(action, cx));
        });
        let settings_entity = entity.clone();
        let settings_dispatch: settings_shell::Dispatch = Rc::new(move |gesture, window, cx| {
            let _ = settings_entity.update(cx, |this, cx| {
                this.handle_settings_gesture(gesture, window, cx)
            });
        });
        let locale = cx.global::<Catalog>().locale();

        let agent_preset_remote = NativeAgentPresetsRemote::new(host_bridge.clone());
        let agent_preset_settings = NativeSettingsUpdateRemote::new(host_bridge.clone());
        let agent_preset_form = AgentPresetSnapshotStore::new(PresetFormSnapshot {
            status: ConfigFormStatus::Loading,
            writable: false,
            revision: None,
        });
        let agent_preset_copy =
            Rc::new(dsh_client_ui_agent_preset::units::u154b::AgentPresetCopy { locale });
        let agent_preset_section_remote = agent_preset_remote.clone();
        let agent_preset_section_controller = AgentPresetSectionController::new(
            agent_preset_remote,
            agent_preset_settings,
            Rc::new(agent_preset_form.clone()),
            agent_preset_copy,
        );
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
                let remote = agent_preset_section_remote.clone();
                let runtime = runtime.clone();
                Rc::new(move |id: &str, _: &mut Window, cx: &mut App| {
                    let controller = controller.clone();
                    let id = id.to_owned();
                    let sync = {
                        let state = runtime.read(cx);
                        let active_session = state.active_session_id.clone();
                        active_session.and_then(|session_id| {
                            let blank = state.sessions.as_ref().is_some_and(|sessions| {
                                sessions
                                    .list_snapshot()
                                    .by_id
                                    .get(&session_id)
                                    .is_some_and(|snapshot| snapshot.blank)
                            });
                            blank.then(|| {
                                let session_id =
                                    dsh_client_ui_agent_preset::units::u154b::types::SessionId(
                                        session_id.as_str().to_owned(),
                                    );
                                let remote = remote.clone();
                                Rc::new(move |agent_preset: String| {
                                    let remote = remote.clone();
                                    let session_id = session_id.clone();
                                    async move {
                                        remote
                                            .select(&session_id, &agent_preset)
                                            .await
                                            .err()
                                            .map(|error| error.message)
                                    }
                                    .boxed_local()
                                }) as BlankSessionSync
                            })
                        })
                    };
                    cx.spawn(async move |_| {
                        controller.make_default(&id, sync).await;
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
                start_creator_draft: None,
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
        let account_ui = cx.new(|_| AccountUi::new(locale, false));
        let account_events = cx.subscribe(&account_ui, |this, _, command, cx| {
            this.handle_account_command(command.clone(), cx);
        });
        let (models_store, models_host, models_editor_host) =
            models_host::build_models_store(host_bridge.clone());
        let models_model_host = models_editor_host.clone();
        let models_section = cx.new(|cx| {
            ModelsSettingsSection::with_native_schema(
                models_store.clone(),
                models_host.clone(),
                models_editor_host.clone(),
                models_editor_host,
                window,
                cx,
            )
        });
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
                id: "schedule".into(),
                order: 10,
                label: ScheduleCopy::manager(language).template("panel").to_owned(),
                icon_glyph: "clock-outline",
                trailing_badge: None,
            },
        ];
        let sidebar_open = f32::from(window.viewport_size().width) >= layout::SIDEBAR_AUTO_COLLAPSE;
        let mut sidebar_state = SidebarState::default();
        sidebar_state.collapsed = !sidebar_open;
        sidebar_state.width = layout::SIDEBAR_DEFAULT;
        let (host_events, host_rx) = mpsc::channel();
        let plugin_manager_surface = cx.new(|cx| {
            plugin_manager::PluginManagerSurface::new(
                host_bridge.clone(),
                host_events.clone(),
                window,
                cx,
            )
        });
        let (terminal_roster_sender, terminal_roster_receiver) = mpsc::channel();
        let mut settings_onboarding_registry = SettingsOnboardingRegistry::default();
        settings_onboarding_registry.register("deepseek-official", 0);
        let mut this = Self {
            sidebar_open,
            sidebar_state,
            sidebar_panels,
            sidebar_dispatch,
            settings_state: SettingsShellState::default(),
            settings_onboarding_registry,
            deepseek_onboarding: None,
            settings_document: SettingsDocumentState::default(),
            settings_desktop_update: DesktopUpdateView::default(),
            settings_nav_scroll: ScrollHandle::new(),
            settings_options_scroll: ScrollHandle::new(),
            settings_dispatch,
            host_bridge,
            host_events,
            settings_values: BTreeMap::new(),
            settings_loading: false,
            settings_writable: false,
            settings_error: None,
            models_store,
            models_section,
            models_host,
            models_model_host,
            browser_settings_report,
            account_ui,
            account_state: None,
            account_profile: None,
            account_balance: None,
            account_requests: HashMap::new(),
            agent_presets: None,
            agent_preset_section_controller,
            agent_preset_section,
            agent_preset_form,
            _agent_preset_section_observation: agent_preset_section_observation,
            plugin_bundles: None,
            plugin_manager_surface,
            connection_indicator: Some(ConnectionIndicatorState::Connecting),
            developer_tools: false,
            session_log_upload: false,
            sidebar_width: layout::SIDEBAR_DEFAULT,
            last_viewport: f32::from(window.viewport_size().width),
            composer,
            workspace_browser,
            session_rename,
            archive_confirm,
            right_sidebar,
            workspace_snapshot,
            workspace_view_store: WorkspaceViewStore::new(),
            workspace_dirty: false,
            workspace_search_request: 0,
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
            runtime_revision: 0,
            usage_open_turns: BTreeSet::new(),
            copied_turn: None,
            clock_now_ms: chrono::Utc::now().timestamp_millis(),
            transcript_list: ListState::new(0, ListAlignment::Bottom, px(600.0)),
            transcript_limits: ResidencyLimits::default(),
            stats_open: ComposerStatsOpen::default(),
            context_meter_open: false,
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
            file_workspace_key: workspace
                .as_ref()
                .map(|backend| format!("manual:{}", backend.root().display())),
            file_workspace_generation: 0,
            workspace,
            workspace_error,
            workspace_truncated: false,
            workspace_status: None,
            base_entries: Vec::new(),
            files_query: String::new(),
            loaded_dirs: BTreeSet::new(),
            scan_generation: 0,
            search_generation: 0,
            document_generation: 0,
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
            _subscriptions: vec![
                appearance,
                account_events,
                composer_events,
                session_rename_events,
                archive_confirm_events,
                workspace_events,
                runtime_subscription,
                terminal_shutdown,
                files_events,
                document_events,
            ],
        };
        this.refresh_workspace(cx);
        this.load_open_apps(cx);
        this.start_workspace_polling(cx);
        this.start_host_listener(host_rx, cx);
        this.start_run_clock(cx);
        this.host_bridge
            .spawn_events_stream(this.host_events.clone());
        this.refresh_account_data(cx);
        this.request_settings_describe();
        this
    }

    fn run_clock_paused(&self) -> bool {
        matches!(
            self.connection_indicator,
            Some(ConnectionIndicatorState::Connecting | ConnectionIndicatorState::Disconnected)
        )
    }

    /// Keep one whole-second clock for the running-turn row. The oracle freezes
    /// the visible value while the client connection is recovering and jumps to
    /// wall-clock elapsed time after reconnection; withholding updates here is
    /// exactly that pause, not an adjustment of the Turn start.
    fn start_run_clock(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |entity, cx| {
            loop {
                Timer::after(Duration::from_millis(1_000)).await;
                if entity
                    .update(cx, |this, cx| {
                        if this.run_clock_paused() {
                            return;
                        }
                        let now = chrono::Utc::now().timestamp_millis();
                        if now != this.clock_now_ms {
                            this.clock_now_ms = now;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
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
                if !events.is_empty() {
                    let _ = entity.update(cx, |this, cx| {
                        for event in events {
                            this.apply_host_event(event, cx);
                        }
                        cx.notify();
                    });
                }
                Timer::after(Duration::from_millis(50)).await;
            }
        })
        .detach();
    }

    fn request_settings_describe(&mut self) {
        if self.settings_loading {
            return;
        }
        self.settings_loading = true;
        self.host_bridge
            .spawn_rpc("settings/describe", Vec::new(), self.host_events.clone());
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

    fn apply_host_event(&mut self, event: HostEvent, cx: &mut Context<Self>) {
        if event.method == "$events" {
            if let Ok(value) = event.result {
                let name = value
                    .get("event")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let args = value.get("args").cloned().unwrap_or(Value::Null);
                self.plugin_manager_surface.update(cx, |surface, cx| {
                    surface.handle_host_event(&name, &args, cx);
                });
                let updated_ns = args
                    .as_array()
                    .and_then(|args| args.first())
                    .and_then(|ns| ns.as_str().or_else(|| ns.get("ns").and_then(Value::as_str)));
                if name == "settings/document-updated"
                    && updated_ns == Some("agent-preset-registry")
                {
                    let section = self.agent_preset_section_controller.clone();
                    cx.spawn(async move |_, _| {
                        section.load().await;
                    })
                    .detach();
                }
            }
            return;
        }
        if event.method.starts_with("pluginManager/") || event.method == "pluginInventory/list" {
            self.plugin_manager_surface.update(cx, |surface, cx| {
                surface.handle_rpc(event.method, event.result, cx);
            });
            return;
        }
        match event.method {
            "settings/describe" => {
                self.settings_loading = false;
                match event.result {
                    Ok(value) => {
                        self.connection_indicator = None;
                        if Self::wire_json_allowed(&value) {
                            self.apply_settings_describe(&value, cx);
                            let load = self.agent_preset_section_controller.load();
                            cx.spawn(async move |_, _| {
                                load.await;
                            })
                            .detach();
                        } else {
                            self.settings_error =
                                Some("settings/describe exceeded the shell memory budget".into());
                        }
                    }
                    Err(error) => {
                        self.connection_indicator = Some(ConnectionIndicatorState::Disconnected);
                        self.settings_error = Some(error.clone());
                        self.settings_document.apply_describe(None, Some(error));
                    }
                }
            }
            "settings/mutate" => match event.result {
                Ok(value) => {
                    self.settings_error = None;
                    if let Some(ns) = value.get("ns").and_then(Value::as_str)
                        && Self::wire_json_allowed(&value)
                        && (self.settings_values.contains_key(ns)
                            || self.settings_values.len() < 128)
                    {
                        self.settings_values.insert(ns.to_owned(), value);
                    }
                }
                Err(error) => {
                    self.settings_error = Some(error);
                    self.request_settings_describe();
                }
            },
            "settings/openSettingsDocument" => {
                self.settings_document
                    .finish_open(event.result.err().map(Into::into));
            }
            "account/getState"
            | "account/startSignIn"
            | "account/cancelSignIn"
            | "account/signOut" => {
                let result = event.result;
                if let Ok(value) = result.clone()
                    && Self::wire_json_allowed(&value)
                {
                    self.account_state = Some(value);
                    self.refresh_account_ui(cx);
                }
                if event.method != "account/getState" {
                    self.settle_account_request(event.method, result.map(|_| None), cx);
                }
            }
            "account/getProfile" => {
                self.account_profile = event.result.ok().filter(Self::wire_json_allowed);
                self.refresh_account_ui(cx);
            }
            "account/getBalance" => {
                self.account_balance = event.result.ok().filter(Self::wire_json_allowed);
                self.refresh_account_ui(cx);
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
            "agentPresets/list" => {
                if let Ok(value) = event.result {
                    self.agent_presets = Some(value);
                }
            }
            "pluginManager/listBundles" => {
                if let Ok(value) = event.result {
                    self.plugin_bundles = Some(value);
                }
            }
            _ => {}
        }
    }

    fn apply_settings_describe(&mut self, value: &Value, cx: &mut Context<Self>) {
        self.settings_error = None;
        self.settings_writable = value
            .get("writable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.settings_document
            .apply_describe(value.get("hasDocument").and_then(Value::as_bool), None);
        if let Some(namespaces) = value.get("namespaces").and_then(Value::as_array) {
            for namespace in namespaces {
                if let Some(ns) = namespace.get("ns").and_then(Value::as_str) {
                    self.settings_values
                        .insert(ns.to_owned(), namespace.clone());
                }
            }
        }
        if let Some(preference) = self.setting("locale", "preference").and_then(Value::as_str) {
            if let Some(locale) = Locale::ALL
                .iter()
                .copied()
                .find(|locale| locale.code() == preference)
            {
                cx.update_global::<Catalog, _>(|catalog, _| catalog.set_locale(locale));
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
        }
        if let Some(enabled) = self
            .setting("ui-settings", "enabled")
            .and_then(Value::as_bool)
        {
            self.developer_tools = enabled;
        }
        if let Some(enabled) = self
            .setting("session-log-deepseek", "enabled")
            .and_then(Value::as_bool)
        {
            self.session_log_upload = enabled;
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
    }

    fn setting(&self, ns: &str, key: &str) -> Option<&Value> {
        self.settings_values.get(ns)?.get("value")?.get(key)
    }

    fn persist_setting(&mut self, ns: &'static str, key: &'static str, value: Value) {
        let revision = self
            .settings_values
            .get(ns)
            .and_then(|namespace| namespace.get("revision"))
            .and_then(Value::as_u64);
        let ops = json!([{ "op": "set", "path": [key], "value": value }]);
        let mut args = vec![json!(ns), ops];
        if let Some(revision) = revision {
            args.push(json!(revision));
        }
        self.host_bridge
            .spawn_rpc("settings/mutate", args, self.host_events.clone());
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

    fn refresh_account_data(&mut self, cx: &App) {
        self.host_bridge
            .spawn_rpc("account/getState", Vec::new(), self.host_events.clone());
        self.host_bridge.spawn_rpc(
            "account/getProfile",
            vec![self.account_client_metadata(cx)],
            self.host_events.clone(),
        );
        self.host_bridge.spawn_rpc(
            "account/getBalance",
            vec![self.account_client_metadata(cx)],
            self.host_events.clone(),
        );
    }

    fn refresh_account_ui(&mut self, cx: &mut Context<Self>) {
        let snapshot = Self::account_snapshot(
            self.account_state.as_ref(),
            self.account_profile.as_ref(),
            self.account_balance.as_ref(),
        );
        self.account_ui.update(cx, |ui, cx| {
            ui.set_snapshot(snapshot, cx);
        });
    }

    fn account_snapshot(
        state: Option<&Value>,
        profile: Option<&Value>,
        balance: Option<&Value>,
    ) -> AccountSnapshotUi {
        let mut snapshot = AccountSnapshotUi::default();
        let Some(state) = state else {
            return snapshot;
        };
        let links = state.get("links").cloned().unwrap_or_else(|| json!({}));
        let usage = links
            .get("usageUrl")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let top_up = links
            .get("topUpUrl")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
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
                id: SharedString::from(
                    attempt
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                ),
                authorize_url: attempt
                    .get("authorizeUrl")
                    .and_then(Value::as_str)
                    .map(|value| SharedString::from(value.to_owned())),
                phase,
                no_response: attempt.get("errorCode").and_then(Value::as_str)
                    == Some("no-response"),
            })
        });
        snapshot.identity = Some(AccountIdentityUi {
            signed_in,
            attempt,
            usage_url: usage.into(),
            top_up_url: top_up.into(),
            account_url: account_url.into(),
        });
        snapshot.profile = profile.map(|value| {
            if value.get("status").and_then(Value::as_str) == Some("ready") {
                let profile = value.get("value").cloned().unwrap_or_else(|| json!({}));
                AccountQuery::Ready(AccountProfileUi {
                    id: profile
                        .get("id")
                        .and_then(Value::as_str)
                        .map(|value| SharedString::from(value.to_owned())),
                    avatar_url: profile
                        .get("avatarUrl")
                        .and_then(Value::as_str)
                        .map(|value| SharedString::from(value.to_owned())),
                    name: profile
                        .get("name")
                        .and_then(Value::as_str)
                        .map(|value| SharedString::from(value.to_owned())),
                    contact: profile
                        .get("contact")
                        .and_then(Value::as_str)
                        .map(|value| SharedString::from(value.to_owned())),
                })
            } else {
                AccountQuery::Failed
            }
        });
        snapshot.balance = balance.map(|value| {
            if value.get("status").and_then(Value::as_str) == Some("ready") {
                let wallet = |wallet: &Value| AccountWalletUi {
                    balance: wallet
                        .get("balance")
                        .and_then(Value::as_str)
                        .unwrap_or("0")
                        .to_owned(),
                    cny: wallet.get("currency").and_then(Value::as_str) == Some("CNY"),
                };
                AccountQuery::Ready(AccountBalanceUi {
                    purchased: value
                        .get("value")
                        .and_then(Value::as_array)
                        .map(|rows| rows.iter().map(wallet).collect())
                        .unwrap_or_default(),
                    granted: value
                        .get("bonusWallets")
                        .and_then(Value::as_array)
                        .map(|rows| rows.iter().map(wallet).collect())
                        .unwrap_or_default(),
                })
            } else {
                AccountQuery::Failed
            }
        });
        snapshot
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

    fn spawn_account_write(&mut self, method: &'static str, request: u64, args: Vec<Value>) {
        self.account_requests.insert(method, request);
        self.host_bridge
            .spawn_rpc(method, args, self.host_events.clone());
    }

    fn handle_account_command(&mut self, command: AccountCommand, cx: &mut Context<Self>) {
        match command {
            AccountCommand::RefreshAccount | AccountCommand::RefreshDetails => {
                self.refresh_account_data(cx);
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
                        let args = vec![client, json!(origin), json!("desktop")];
                        host_rpc(&backend, "account/startSignIn", args).await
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
                    vec![json!(attempt.as_str())],
                );
            }
            AccountCommand::CheckRunning { request } => {
                self.spawn_account_write("account/hasRunningAccountTasks", request, Vec::new());
            }
            AccountCommand::SignOut { request } => {
                self.spawn_account_write(
                    "account/signOut",
                    request,
                    vec![self.account_client_metadata(cx)],
                );
            }
            AccountCommand::OpenSettings { account } => {
                self.settings_state.open();
                if account {
                    self.settings_state.select("account".to_owned());
                    self.refresh_account_data(cx);
                }
            }
            AccountCommand::OpenExternal(url) | AccountCommand::OpenAuthorization { url, .. } => {
                cx.open_url(&url);
            }
            AccountCommand::CopyAuthorization { attempt, url, .. } => {
                cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
                self.account_ui.update(cx, |ui, cx| {
                    ui.clipboard_result(&attempt, &url, true, cx);
                });
            }
            AccountCommand::UseApiKey { model_onboarding } => {
                if !model_onboarding {
                    self.settings_state
                        .request_onboarding("deepseek-official".to_owned());
                    self.ensure_models_loaded(cx);
                }
            }
            AccountCommand::SetLoginVisible(_) => {}
            AccountCommand::AvatarFailed { .. }
            | AccountCommand::Contact
            | AccountCommand::SetModelOnboarding(_)
            | AccountCommand::CompleteModelOnboarding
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
        }
        cx.notify();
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
                Vec::new(),
                self.host_events.clone(),
            ),
            _ => {}
        }
    }

    fn handle_sidebar_action(&mut self, action: SidebarAction, cx: &mut Context<Self>) {
        match action {
            SidebarAction::ToggleSidebar => {
                self.sidebar_open = !self.sidebar_open;
                self.sidebar_state.toggle_collapsed();
            }
            SidebarAction::StartSession(_) => self.reset_session(cx),
            SidebarAction::SelectPanel(id) => {
                self.sidebar_state.select_panel(id.clone());
                if id == "plugins" {
                    self.refresh_plugin_manager(cx);
                }
            }
            SidebarAction::SetPinned { id, pinned } => {
                self.sidebar_state.pins.set_pinned(&id, pinned);
            }
            SidebarAction::ToggleMoreMenu => {
                self.sidebar_state.more_open = !self.sidebar_state.more_open;
            }
            SidebarAction::DismissMoreMenu => {
                self.sidebar_state.more_open = false;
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

    fn refresh_plugin_manager(&mut self, cx: &mut Context<Self>) {
        self.plugin_manager_surface.update(cx, |surface, cx| {
            surface.refresh(cx);
        });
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
                self.request_settings_describe();
            }
            G::Close => {
                self.unmount_agent_preset_section(window, cx);
                self.settings_state.close()
            }
            G::SelectSection(id) => {
                if id == "plugins" {
                    if self.settings_state.active_id.as_deref() == Some("agent-presets") {
                        self.unmount_agent_preset_section(window, cx);
                    }
                    self.settings_state.close();
                    self.sidebar_open = true;
                    self.sidebar_state.collapsed = false;
                    self.sidebar_state.select_panel("plugins");
                    self.refresh_plugin_manager(cx);
                } else {
                    if self.settings_state.active_id.as_deref() == Some("agent-presets")
                        && id != "agent-presets"
                    {
                        self.unmount_agent_preset_section(window, cx);
                    }
                    self.settings_state.select(id.clone());
                    self.request_section_data(&id, cx);
                }
            }
            G::OpenSection(id) => {
                if id == "plugins" {
                    self.settings_state.close();
                    self.sidebar_open = true;
                    self.sidebar_state.collapsed = false;
                    self.sidebar_state.select_panel("plugins");
                    self.refresh_plugin_manager(cx);
                } else {
                    self.settings_state.open();
                    self.request_section_data(&id, cx);
                    self.settings_state.select(id);
                }
            }
            G::OpenOnboarding(id) => {
                self.settings_state.request_onboarding(id);
                self.ensure_models_loaded(cx);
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
        cx.notify();
    }

    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_state.open {
            self.unmount_agent_preset_section(window, cx);
            self.settings_state.close();
        } else {
            self.settings_state.open();
            self.request_settings_describe();
        }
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
                self.search_generation += 1;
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
        self.scan_generation += 1;
        let generation = self.scan_generation;
        let expanded: Vec<String> = self.loaded_dirs.iter().cloned().collect();
        cx.spawn(async move |this, cx| {
            let scan = cx
                .background_executor()
                .spawn(async move { backend.scan_visible(&expanded) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.scan_generation {
                    return;
                }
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
                cx.notify();
            });
        })
        .detach();
    }

    fn poll_selected_document(&mut self, cx: &mut Context<Self>) {
        let (Some(path), Some(backend)) = (self.selected_file.clone(), self.workspace.clone())
        else {
            return;
        };
        let known = self.preview_tab.version.clone();
        cx.spawn(async move |this, cx| {
            let version = cx
                .background_executor()
                .spawn(async move { backend.version(&path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.preview_tab.auto_refresh {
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
        self.search_generation += 1;
        let generation = self.search_generation;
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
                if generation == this.search_generation && this.files_query == query {
                    match scan {
                        Ok(scan) => {
                            this.workspace_error = None;
                            this.apply_file_entries(scan.entries, scan.truncated, cx);
                        }
                        Err(error) => this.workspace_error = Some(error),
                    }
                    cx.notify();
                }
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
        self.document_generation += 1;
        let generation = self.document_generation;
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
                if generation != this.document_generation {
                    return;
                }
                match result {
                    Ok(tab) => this.preview_tab = tab,
                    Err(failure) => {
                        this.preview_tab.loading = false;
                        this.preview_tab.failure = Some(failure);
                    }
                }
                this.update_document_snapshot(cx);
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
        self.workspace_status = Some("Importing dropped files…".into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let imported = cx
                .background_executor()
                .spawn(async move { backend.import_paths(&paths, &destination) })
                .await;
            let _ = this.update(cx, |this, cx| {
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
        if self.settings_state.open {
            self.settings_state.close();
            cx.notify();
            return;
        }
        if self.sidebar_state.more_open {
            self.sidebar_state.more_open = false;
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
                connect_workspace_session(sessions.clone(), workspaces, workspace_id).await;
            match result {
                Ok(session_id) => {
                    let _ = cx.update(|cx| {
                        install_session_runtime(runtime_entity, sessions, terminals, session_id, cx)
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
        self.stats_open = ComposerStatsOpen::default();
        self.context_meter_open = false;
        self.usage_open_turns.clear();
        self.copied_turn = None;
        self.composer.update(cx, |input, cx| {
            input.set_draft(Draft::new(""), cx);
            input.set_placeholder(cx.t(ns::CONVERSATION, "placeholder.hero"), cx);
        });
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
            let result = connect_workspace_session(sessions.clone(), workspaces, target).await;
            match result {
                Ok(session_id) => {
                    let _ = cx.update(|cx| {
                        install_session_runtime(runtime_entity, sessions, terminals, session_id, cx)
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
                        this.workspace_error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn active_workspace_session_orders(&self, cx: &Context<Self>) -> HashMap<String, Vec<String>> {
        let runtime = self.runtime.read(cx);
        let (Some(sessions), Some(workspaces)) =
            (runtime.sessions.as_ref(), runtime.workspaces.as_ref())
        else {
            return HashMap::new();
        };
        let list = ui_session_list(&sessions.list_snapshot());
        let workspace_snapshot = workspaces.snapshot();
        let workspaces = ui_workspace_views(&workspace_snapshot);
        let row_state = SessionRowState {
            pinned_session_ids: workspace_snapshot.pinned_session_ids.clone(),
            archived_session_ids: workspace_snapshot.archived_session_ids.clone(),
            archived_filter: self.workspace_view_store.state().archived_filter,
        };
        let current_blank = list
            .main_session_id()
            .and_then(|id| list.by_id.get(id))
            .filter(|summary| summary.blank)
            .map(|summary| summary.id.clone());
        let inputs = OrderingInputs {
            list: &list,
            order_by: self.workspace_view_store.state().order_by,
            session_order_by_account: &self.workspace_view_store.state().session_order_by_account,
            row_state,
            current_blank,
        };
        let ordered_workspaces: Vec<_> = workspaces
            .iter()
            .map(|workspace| {
                let mut ordered = workspace.clone();
                ordered.session_ids = ordered_workspace_sessions(workspace, &inputs);
                ordered
            })
            .collect();
        let ungrouped_members = ungrouped_member_ids(&list, &workspaces);
        let ungrouped = ordered_ungrouped_sessions(&ungrouped_members, &inputs);
        let flat = ordered_flat_sessions(&inputs);
        active_session_orders(&ordered_workspaces, &ungrouped, &flat)
    }

    fn sync_workspace_sessions(&mut self, cx: &mut Context<Self>) {
        let active_session_id = self.runtime.read(cx).active_session_id.clone();
        let runtime = self.runtime.read(cx);
        let sessions = match runtime.sessions.as_ref() {
            Some(sessions) => sessions,
            None => return,
        };
        let list = sessions.list_snapshot();
        let workspace_snapshot = runtime.workspaces.as_ref().map(|model| model.snapshot());
        let browser_snapshot = workspace_browser_snapshot(
            &list,
            workspace_snapshot.as_ref(),
            &self.workspace_view_store,
            true,
            sessions.search_result_limit,
            self.workspace_search_request,
        );
        if self.workspace_snapshot != browser_snapshot {
            self.workspace_snapshot = browser_snapshot;
            self.publish_workspace_snapshot(cx);
        }
        if let Some(workspace_snapshot) = workspace_snapshot {
            self.rebind_file_workspace(&workspace_snapshot, &list, active_session_id.as_ref());
        }
    }

    fn rebind_file_workspace(
        &mut self,
        workspace_snapshot: &workspace_api::WorkspaceSnapshot,
        sessions: &api::SessionListState,
        active_session_id: Option<&api::SessionId>,
    ) {
        let location = active_session_id.and_then(|session_id| {
            workspace_location_for_session(workspace_snapshot, sessions, session_id)
        });
        let Some((workspace_id, path)) = location else {
            return;
        };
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
            }
            Err(error) => {
                self.workspace_error = Some(error);
            }
        }
    }

    fn search_workspace_sessions_remote(&mut self, query: String, cx: &mut Context<Self>) {
        if let Some(cancel) = self.workspace_search_cancel.take() {
            cancel.cancel();
        }
        let cancel = api::CancelToken::new();
        self.workspace_search_cancel = Some(cancel.clone());
        let browser = self.workspace_browser.clone();
        let Some(sessions) = self.runtime.read(cx).sessions.clone() else {
            browser.update(cx, |browser, cx| browser.fail_remote_search(&query, cx));
            return;
        };
        cx.spawn(async move |_, cx| {
            let result = sessions.search(query.clone(), cancel).await;
            let _ = browser.update(cx, |browser, cx| match result {
                Ok(value) => {
                    let page = ui_workspace_model::ContentSearchPage {
                        items: value
                            .items
                            .into_iter()
                            .map(|item| ui_workspace_model::SessionSearchResultItem {
                                session_id: item.session_id.as_str().to_owned(),
                                snippet: item.snippet,
                            })
                            .collect(),
                        has_more: value.has_more,
                    };
                    browser.complete_remote_search(&query, page, cx);
                }
                Err(error) if error.code == "gateway/cancelled" => {}
                Err(_) => browser.fail_remote_search(&query, cx),
            });
        })
        .detach();
    }

    fn archive_session_row(
        &mut self,
        session_id: String,
        stop_activity: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        let display_title = self
            .runtime
            .read(cx)
            .sessions
            .as_ref()
            .and_then(|sessions| {
                sessions
                    .list_snapshot()
                    .by_id
                    .get(&api::SessionId::new(session_id.clone()))
                    .map(|summary| summary.display_title.clone())
            })
            .unwrap_or_else(|| session_id.clone());
        let archive_confirm = self.archive_confirm.clone();
        cx.spawn(async move |this, cx| {
            let result = workspaces
                .archive_session(session_id.clone(), stop_activity)
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    workspace_api::RemoteResult::Ok(_) => {
                        if stop_activity {
                            archive_confirm.update(cx, |view, cx| view.hop_resolved(cx));
                        }
                        this.sync_workspace_sessions(cx);
                    }
                    workspace_api::RemoteResult::Err(error) => {
                        let message = format!("{}: {}", error.code, error.message);
                        if stop_activity {
                            archive_confirm.update(cx, |view, cx| view.hop_rejected(message, cx));
                        } else if error.code == "workspace/session-active" {
                            if let Some(activity) = archive_activity_from_failure(&error) {
                                let request = SessionArchiveConfirmRequest {
                                    session_id: session_id.clone(),
                                    display_title: display_title.clone(),
                                    activity,
                                };
                                archive_confirm.update(cx, |view, cx| view.open(&request, cx));
                            } else {
                                this.runtime.update(cx, |runtime, cx| {
                                    runtime.error = Some(message);
                                    cx.notify();
                                });
                            }
                        } else {
                            this.runtime.update(cx, |runtime, cx| {
                                runtime.error = Some(message);
                                cx.notify();
                            });
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn unarchive_session_row(&mut self, session_id: String, cx: &mut Context<Self>) {
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = workspaces.unarchive_session(session_id).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    workspace_api::RemoteResult::Ok(_) => this.sync_workspace_sessions(cx),
                    workspace_api::RemoteResult::Err(error) => {
                        this.runtime.update(cx, |runtime, cx| {
                            runtime.error = Some(format!("{}: {}", error.code, error.message));
                            cx.notify();
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pin_session_row(&mut self, session_id: String, pinned: bool, cx: &mut Context<Self>) {
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = if pinned {
                workspaces.pin_session(session_id.clone()).await
            } else {
                workspaces.unpin_session(session_id.clone()).await
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    workspace_api::RemoteResult::Ok(_) => {
                        if pinned {
                            this.apply_pin_order(&session_id, cx);
                        }
                        this.sync_workspace_sessions(cx);
                    }
                    workspace_api::RemoteResult::Err(error) => {
                        this.runtime.update(cx, |runtime, cx| {
                            runtime.error = Some(format!("{}: {}", error.code, error.message));
                            cx.notify();
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_pin_order(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let runtime = self.runtime.read(cx);
        let (Some(sessions), Some(workspaces)) =
            (runtime.sessions.as_ref(), runtime.workspaces.as_ref())
        else {
            return;
        };
        let list = ui_session_list(&sessions.list_snapshot());
        let workspace_snapshot = workspaces.snapshot();
        let workspace_views = ui_workspace_views(&workspace_snapshot);
        let row_state = SessionRowState {
            pinned_session_ids: workspace_snapshot.pinned_session_ids.clone(),
            archived_session_ids: workspace_snapshot.archived_session_ids.clone(),
            archived_filter: self.workspace_view_store.state().archived_filter,
        };
        let source = pin_order_source(&workspace_views, &list, row_state);
        let accounts = pin_order_accounts(&workspace_views, session_id);
        self.workspace_view_store
            .pin_session_order(session_id, &accounts, &source);
        self.publish_workspace_snapshot(cx);
    }

    fn open_session_rename(
        &mut self,
        session_id: String,
        current_title: String,
        cx: &mut Context<Self>,
    ) {
        let target = SessionRenameTarget {
            session_id,
            current_title,
        };
        self.session_rename
            .update(cx, |view, cx| view.open(&target, cx));
    }

    fn rename_session_row(&mut self, session_id: String, title: String, cx: &mut Context<Self>) {
        let Some(sessions) = self.runtime.read(cx).sessions.clone() else {
            return;
        };
        let rename_view = self.session_rename.clone();
        cx.spawn(async move |_, cx| {
            let outcome = async {
                let reference = sessions.retain(
                    SessionTarget::Session(api::SessionId::new(session_id)),
                    "workspaceOperation",
                    Vec::new(),
                    None,
                    None,
                )?;
                let binding = reference.ready().await?;
                binding
                    .session
                    .rename(title)
                    .await
                    .map_err(|error| error.to_string())
            }
            .await;
            let _ = rename_view.update(cx, |view, cx| match outcome {
                Ok(_) => view.hop_resolved(cx),
                Err(error) => view.hop_rejected(error, cx),
            });
        })
        .detach();
    }

    fn insert_workspace_before(
        &mut self,
        workspace_id: String,
        anchor: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(workspaces) = self.runtime.read(cx).workspaces.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = workspaces.insert_before(workspace_id, anchor).await;
            let _ = this.update(cx, |this, cx| {
                if let workspace_api::RemoteResult::Err(error) = result {
                    this.runtime.update(cx, |runtime, cx| {
                        runtime.error = Some(format!("{}: {}", error.code, error.message));
                        cx.notify();
                    });
                }
                this.sync_workspace_sessions(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn retain_workspace_account_keys(&mut self, keys: &[String], cx: &mut Context<Self>) {
        let state = self.workspace_view_store.state();
        let has_stale = state
            .group_expansion
            .keys()
            .chain(state.session_order_by_account.keys())
            .any(|key| !keys.iter().any(|candidate| candidate == key));
        if has_stale {
            self.workspace_view_store.retain_account_keys(keys);
            self.publish_workspace_snapshot(cx);
        }
    }

    fn notify_archived_not_openable(&mut self, cx: &mut Context<Self>) {
        let copy = workspace_copy(cx.global::<Catalog>().locale());
        let message = copy.t("toast.archivedNotOpenable").to_string();
        self.runtime.update(cx, |runtime, cx| {
            runtime.error = Some(message);
            cx.notify();
        });
    }

    fn publish_workspace_snapshot(&mut self, cx: &mut Context<Self>) {
        self.workspace_dirty = true;
        cx.notify();
    }

    fn set_workspace_group_expanded(&mut self, key: &str, expanded: bool, cx: &mut Context<Self>) {
        self.workspace_view_store.set_group_expanded(key, expanded);
        self.workspace_snapshot
            .group_expansion
            .insert(key.to_owned(), expanded);
        self.publish_workspace_snapshot(cx);
    }

    fn select_workspace_session(&mut self, session: &str, cx: &mut Context<Self>) {
        self.stats_open = ComposerStatsOpen::default();
        self.context_meter_open = false;
        self.usage_open_turns.clear();
        self.copied_turn = None;
        self.publish_workspace_snapshot(cx);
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

    fn branch_turn_at(
        &mut self,
        at_seq: u64,
        parent_message_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let (sessions, terminals, source_session_id) = {
            let runtime = self.runtime.read(cx);
            (
                runtime.sessions.clone(),
                runtime.terminals.clone(),
                runtime.active_session_id.clone(),
            )
        };
        let (Some(sessions), Some(terminals), Some(source_session_id)) =
            (sessions, terminals, source_session_id)
        else {
            self.runtime.update(cx, |runtime, cx| {
                runtime.error = Some("Session fork is unavailable until the host connects".into());
                cx.notify();
            });
            return;
        };
        let plan = fork_at_plan(
            source_session_id.as_str(),
            at_seq,
            parent_message_id.as_deref(),
        );
        let at_seq = i64::try_from(plan.at_seq).unwrap_or(i64::MAX);
        let shell_entity = cx.entity();
        let runtime_entity = self.runtime.clone();
        cx.spawn(async move |_, cx| {
            let result = sessions
                .fork(
                    source_session_id,
                    Some(at_seq),
                    plan.increase_title,
                    None,
                    None,
                )
                .await;
            match result {
                Ok(child_id) => {
                    let _ = shell_entity.update(cx, |this, cx| {
                        this.publish_workspace_snapshot(cx);
                        install_session_runtime(
                            runtime_entity.clone(),
                            sessions.clone(),
                            terminals.clone(),
                            child_id,
                            cx,
                        );
                    });
                }
                Err(error) => {
                    let _ = runtime_entity.update(cx, |runtime, cx| {
                        runtime.error = Some(error.to_string());
                        cx.notify();
                    });
                }
            }
        })
        .detach();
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
        if self.runtime.read(cx).reference.is_none() {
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
        self.terminal_scrolls
            .remove(&(session.clone(), key.to_owned()));
        self.terminal_views.remove(&(session, key.to_owned()));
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

    fn panel_navigation(&self, wide: bool, cx: &App) -> Div {
        let p = cx.theme().palette;
        let mut list = div().flex().flex_col().gap(px(2.0)).mb(px(6.0));
        if !wide {
            list = list.items_center();
        }
        for panel in self
            .sidebar_state
            .visible_pinned_panels(&self.sidebar_panels)
        {
            let active = self.sidebar_state.active_panel_id.as_deref() == Some(panel.id.as_str());
            let dispatch = self.sidebar_dispatch.clone();
            let id = panel.id.clone();
            let glyph = panel.icon_glyph;
            let label = panel.label.clone();
            let row = div()
                .id(SharedString::from(format!("sidebar-panel-{}", panel.id)))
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
                let mut menu = div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .p(px(4.0))
                    .mt(px(2.0))
                    .rounded(px(radius::MD))
                    .bg(p.alias_bg_layer_2)
                    .border(px(0.5))
                    .border_color(p.alias_border_l2);
                for panel in &self.sidebar_panels {
                    let pinned = self.sidebar_state.pins.is_pinned(&panel.id);
                    let open_dispatch = self.sidebar_dispatch.clone();
                    let pin_dispatch = self.sidebar_dispatch.clone();
                    let open_id = panel.id.clone();
                    let pin_id = panel.id.clone();
                    let mut item = div()
                        .id(SharedString::from(format!(
                            "sidebar-more-item-{}",
                            panel.id
                        )))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .h(px(32.0))
                        .px(px(8.0))
                        .rounded(px(radius::SM))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            open_dispatch(SidebarAction::SelectPanel(open_id.clone()), window, cx);
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .min_w_0()
                                .child(
                                    icon(panel.icon_glyph)
                                        .size(15.0)
                                        .color(p.alias_label_secondary),
                                )
                                .child(truncated(panel.label.clone()).text_size(px(13.0))),
                        );
                    if panel.id != sidebar_shell::FIXED_PANEL_ID {
                        item = item.child(
                            div()
                                .id(SharedString::from(format!("sidebar-more-pin-{}", panel.id)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(22.0))
                                .rounded(px(radius::XS))
                                .hover(move |s| s.bg(p.alias_interactive_bg_active))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cx.stop_propagation();
                                    pin_dispatch(
                                        SidebarAction::SetPinned {
                                            id: pin_id.clone(),
                                            pinned: !pinned,
                                        },
                                        window,
                                        cx,
                                    );
                                })
                                .child(
                                    icon(if pinned { "pin-fill" } else { "pin-outline" })
                                        .size(12.0)
                                        .color(if pinned {
                                            p.alias_brand_primary
                                        } else {
                                            p.alias_label_tertiary
                                        }),
                                ),
                        );
                    }
                    menu = menu.child(item);
                }
                list = list.child(menu);
            }
        }
        list
    }

    fn settings_trigger(&self, wide: bool, cx: &App) -> Div {
        settings_shell::render_trigger(
            wide,
            self.settings_state.open,
            self.connection_indicator,
            &self.settings_desktop_update,
            cx.global::<Catalog>().locale(),
            &self.settings_dispatch,
            cx,
        )
    }

    fn sidebar(&self, width: f32, drawer: bool, cx: &mut Context<Self>) -> impl IntoElement {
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
                        .child(self.panel_navigation(true, cx))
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
                                .child(self.workspace_browser.clone()),
                        ),
                )
                .child(self.settings_trigger(true, cx))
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
                .child(self.panel_navigation(false, cx))
                .child(div().flex_1())
                .child(self.settings_trigger(false, cx))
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
        let active = self.active_terminal().map(|(key, view)| {
            let session = self.terminal_sidebar.session_id.clone();
            let host_state = view.state.get_snapshot();
            let cache_key = (session, key.clone());
            let presentation = self.terminal_presentations.entry(cache_key).or_default();
            presentation.mount(&view);
            presentation.apply_render(view.as_ref(), &host_state);
            let projected = presentation.view_state(&host_state);
            if projected.writable
                && let Some((cols, rows)) = fit_grid(
                    width - 18.0,
                    body_height,
                    7.8,
                    18.0,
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
            (key, view, projected, cursor)
        });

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
        if let Some((key, view, state, (cursor_row, cursor_col, cursor_hidden))) = active {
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
            let scroll_key = (self.terminal_sidebar.session_id.clone(), key.clone());
            let scroll_state = self.terminal_scrolls.entry(scroll_key).or_default();
            let scroll_top = -f32::from(scroll_state.handle.offset().y);
            let scroll_bottom = f32::from(scroll_state.handle.max_offset().height);
            scroll_state.follow.observe(scroll_top, scroll_bottom);
            if scroll_state.follow.following {
                scroll_state.handle.scroll_to_bottom();
            }
            let terminal_scroll = scroll_state.handle.clone();
            let focused = self.terminal_focus.is_focused(window);
            let cursor_visible = focused
                && state.process_state == Some(TerminalProcessState::Running)
                && !cursor_hidden;
            let mut screen_lines = div().flex().flex_col().min_w_0().relative().children(
                terminal_visible_rows(&state.styled_screen)
                    .iter()
                    .map(|row| {
                        div()
                            .h(px(18.0))
                            .whitespace_nowrap()
                            .child(terminal_row_styled_text(
                                row,
                                &state.theme,
                                p.alias_label_primary,
                                p.alias_bg_layer_1,
                            ))
                            .into_any_element()
                    }),
            );
            if cursor_visible {
                screen_lines = screen_lines.child(
                    div()
                        .absolute()
                        .left(px(cursor_col as f32 * 7.8))
                        .top(px(cursor_row as f32 * 18.0))
                        .w(px(8.0))
                        .h(px(17.0))
                        .rounded(px(1.0))
                        .bg(p.alias_state_business_primary)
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
                    .font_family("ui-monospace, SFMono-Regular, Menlo, Consolas, monospace")
                    .text_size(px(13.0))
                    .line_height(px(18.0))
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
                    .child(scroll_area(
                        SharedString::from(format!(
                            "terminal-scroll-{}-{key}",
                            self.terminal_sidebar.session_id
                        )),
                        &terminal_scroll,
                        Elevation::L1,
                        screen_lines,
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
        rows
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

    fn general_settings_body(&mut self, cx: &mut Context<Self>) -> Div {
        let locale = cx.global::<Catalog>().locale();
        let language = locale.code();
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

        col = col.child(self.settings_row(
            language_title,
            None,
            Some(self.settings_button(
                "settings-language",
                language_label.into(),
                |this, _, cx| {
                    if this.settings_writable {
                        this.cycle_locale(cx);
                    }
                },
                cx,
            )),
            cx,
        ));

        let appearance = match cx.theme().preference {
            dsh_ui_prelude::ThemePreference::System => theme_copy(language, "appearance.system"),
            dsh_ui_prelude::ThemePreference::Light => theme_copy(language, "appearance.light"),
            dsh_ui_prelude::ThemePreference::Dark => theme_copy(language, "appearance.dark"),
        };
        col = col.child(self.settings_row(
            theme_copy(language, "appearance.title"),
            None,
            Some(self.settings_button(
                "settings-appearance",
                appearance.into(),
                |this, _, cx| {
                    if this.settings_writable {
                        this.cycle_appearance(cx);
                    }
                },
                cx,
            )),
            cx,
        ));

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

        col = col.child(
            self.settings_row(
                permission_copy::settings(locale, "title"),
                Some(permission_copy::settings(locale, "description").into()),
                Some(
                    div()
                        .text_size(px(13.0))
                        .text_color(p.alias_label_secondary)
                        .child(permission_copy::settings(locale, "preset.workspaceWrite"))
                        .into_any_element(),
                ),
                cx,
            ),
        );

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
                            this.session_log_upload = !this.session_log_upload;
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
                cx,
            ),
        );

        col.child(
            dsh_client_ui_settings_general::units::u158b::views::render_current_version_row(
                env!("CARGO_PKG_VERSION"),
                locale,
                cx,
            ),
        )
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
        if active == "plugins" {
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

    fn settings_section_body(
        &mut self,
        active: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match active.unwrap_or("general") {
            "general" => self.general_settings_body(cx).into_any_element(),
            "models" => self.models_section.clone().into_any_element(),
            "account" => self
                .account_ui
                .update(cx, |ui, cx| ui.render_section(window, cx)),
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

    fn composer(
        &self,
        hero: bool,
        column: f32,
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
        let dock = self.composer_dock(hero, column, cx);
        div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .child(div().flex().justify_center().w_full().child(card))
            .children(dock)
    }

    /// The chat `performanceUsage` display preference: compact keeps only
    /// speed/cache-hit readings and hides per-turn accounting; detailed adds
    /// counts, totals, and dialogs.
    fn performance_usage_mode(&self) -> PerformanceUsageMode {
        self.settings_values
            .get(CHAT_SETTINGS_NAMESPACE)
            .and_then(|namespace| namespace.get("value"))
            .map(ChatSettings::from_value)
            .unwrap_or_default()
            .performance_usage
    }

    /// The `conversation.composer.dock` row: whole-log statistics pills in dock
    /// order followed by the context occupancy meter. The docked composer
    /// reserves the row height so arriving projections never shift the layout;
    /// the hero hides an empty dock entirely.
    fn composer_dock(
        &self,
        hero: bool,
        column: f32,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let locale = cx.global::<Catalog>().locale();
        let runtime = self.runtime.read(cx);
        let values = &runtime.projection_values;
        let stats = select_session_stats(values)
            .map(WindowStats::from)
            .unwrap_or(runtime.fallback_stats);
        let token_usage = select_token_usage(values);
        let pressure = select_context_pressure(values);
        let breakdown = select_context_breakdown(values);
        let mode = self.performance_usage_mode();
        let activity = activity_pill_model(stats, mode, locale);
        let usage = usage_pill_model(token_usage.as_ref(), mode, locale);
        let entity = cx.entity();
        let stats_dispatch: StatsPillDispatch = Rc::new(move |gesture, _window, cx| {
            let _ = entity.update(cx, |this, cx| {
                apply_stats_pill_gesture(&mut this.stats_open, gesture);
                cx.notify();
            });
        });
        let pills = render_stats_pills(
            activity.as_ref(),
            usage.as_ref(),
            self.stats_open,
            &stats_dispatch,
            cx,
        );
        let meter_state = ContextMeterState {
            pressure,
            breakdown,
            open: self.context_meter_open
                && dsh_client_ui_conversation::units::u117c::context_occupancy(pressure).is_some(),
        };
        let meter_entity = cx.entity();
        let meter_dispatch: ContextMeterDispatch = Rc::new(move |gesture, _window, cx| {
            let _ = meter_entity.update(cx, |this, cx| {
                match gesture {
                    ContextMeterGesture::Toggle => {
                        this.context_meter_open = !this.context_meter_open;
                    }
                    ContextMeterGesture::Close => this.context_meter_open = false,
                }
                cx.notify();
            });
        });
        let meter = render_context_meter(&meter_state, locale.code(), &meter_dispatch, cx);
        if hero && pills.is_empty() && meter.is_none() {
            return None;
        }
        Some(
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(12.0))
                .pt(px(4.0))
                .min_h(px(22.0))
                .w_full()
                .max_w(px(cm::card_max_width(column)))
                .children(pills)
                .children(meter)
                .into_any_element(),
        )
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
        if self.sidebar_state.active_panel_id.as_deref() == Some("plugins") {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(p.alias_bg_base)
                .child(self.plugin_manager_surface.clone());
        }
        let runtime_state = self.runtime.read(cx);
        let snapshot = runtime_state.snapshot();
        let runtime_error = runtime_state.error.clone();
        let turn_tail_events = runtime_state.turn_tail_events();
        let fork_allowed = runtime_state.session.is_some() && runtime_state.sessions.is_some();
        let workflow_nodes = self.central_engine.view_nodes("chat");
        let blank =
            snapshot.rows.is_empty() && workflow_nodes.is_empty() && runtime_error.is_none();
        let chat_locale = cx
            .try_global::<Catalog>()
            .map_or(Locale::En, |catalog| catalog.locale());
        let chat_language = chat_locale.code();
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
                h.child(
                    div()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .min_h(px(conv::TITLE_ROW_MIN_HEIGHT))
                        .child(
                            truncated(title)
                                .text_size(px(16.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.alias_label_primary),
                        ),
                )
            })
            .child(div().flex_1())
            .child(self.terminal_header_button(cx))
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
                        .child(self.composer(true, column, window, cx)),
                )
                .into_any_element()
        } else {
            let width = conv::chat_content_width(column);
            let browser_rows = browser_rows_tail_within_at(
                &snapshot,
                chat_language,
                self.transcript_limits.max_item_bytes,
                self.transcript_limits.max_items,
                self.transcript_limits.max_bytes,
                self.clock_now_ms,
            );
            let mut tail_rows =
                scale_turn_tail_rows_for_browser(transcript_tail_rows(&turn_tail_events));
            for row in &mut tail_rows {
                enforce_row_budget(row, self.transcript_limits.max_item_bytes);
            }
            if tail_rows.len() > MAX_RESIDENT_TURN_TAILS {
                let excess = tail_rows.len() - MAX_RESIDENT_TURN_TAILS;
                tail_rows.drain(..excess);
            }
            let mut transcript_rows = merge_turn_tail_rows(browser_rows, tail_rows);
            retain_rows_tail_within(
                &mut transcript_rows,
                self.transcript_limits.max_items,
                self.transcript_limits.max_bytes,
            );
            if let Some(error) = runtime_error {
                transcript_rows.push(Row::Error {
                    seq: 0,
                    text: error,
                });
            }
            let workflow_rows: Vec<_> = workflow_nodes
                .iter()
                .filter_map(|node| self.workflow_panels.get(&node.key).cloned())
                .collect();
            let chat_row_count = transcript_rows.len();
            let row_count = chat_row_count + workflow_rows.len();
            if self.transcript_list.item_count() != row_count {
                self.transcript_list.reset(row_count);
            }
            let detailed_usage = self.performance_usage_mode() == PerformanceUsageMode::Detailed;
            let usage_open_turns = self.usage_open_turns.clone();
            let copied_turn = self.copied_turn.map(|(turn, _)| turn);
            let shell_entity = cx.entity();
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis() as i64)
                .unwrap_or(0);
            let latest_tail_turn = transcript_rows
                .iter()
                .filter_map(|row| match row {
                    Row::TurnTail { data, .. } => Some(data.turn),
                    _ => None,
                })
                .max();
            let transcript_list = gpui::list(self.transcript_list.clone(), move |index, _, cx| {
                let row = if index < chat_row_count {
                    match &transcript_rows[index] {
                        Row::TurnTail {
                            data,
                            has_later_chat_node,
                            ..
                        } => {
                            let turn = data.turn;
                            let at_seq = data.seq;
                            let parent_message_id = data
                                .closing
                                .as_ref()
                                .and_then(|closing| closing.final_node.as_ref())
                                .and_then(|final_node| final_node.message_id.clone());
                            let copy_text = data
                                .closing
                                .as_ref()
                                .map(|closing| assistant_text(&closing.blocks))
                                .unwrap_or_default();
                            let copy_action = {
                                let entity = shell_entity.clone();
                                Rc::new(move |_window: &mut Window, cx: &mut App| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_text.clone(),
                                    ));
                                    let mut epoch = 0_u64;
                                    let _ = entity.update(cx, |this, cx| {
                                        epoch = this
                                            .copied_turn
                                            .map(|(_, epoch)| epoch.wrapping_add(1))
                                            .unwrap_or(0);
                                        this.copied_turn = Some((turn, epoch));
                                        cx.notify();
                                    });
                                    let entity = entity.clone();
                                    cx.spawn(async move |cx| {
                                        Timer::after(Duration::from_secs(1)).await;
                                        let _ = entity.update(cx, |this, cx| {
                                            if this.copied_turn == Some((turn, epoch)) {
                                                this.copied_turn = None;
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .detach();
                                })
                                    as Rc<dyn Fn(&mut Window, &mut App)>
                            };
                            let usage_toggle = {
                                let entity = shell_entity.clone();
                                Rc::new(move |_window: &mut Window, cx: &mut App| {
                                    let _ = entity.update(cx, |this, cx| {
                                        if !this.usage_open_turns.insert(turn) {
                                            this.usage_open_turns.remove(&turn);
                                        }
                                        if this.usage_open_turns.len() > MAX_RESIDENT_TURN_TAILS
                                            && let Some(oldest) =
                                                this.usage_open_turns.iter().next().copied()
                                        {
                                            this.usage_open_turns.remove(&oldest);
                                        }
                                        cx.notify();
                                    });
                                })
                                    as Rc<dyn Fn(&mut Window, &mut App)>
                            };
                            let branch_action = {
                                let entity = shell_entity.clone();
                                Rc::new(move |_window: &mut Window, cx: &mut App| {
                                    let _ = entity.update(cx, |this, cx| {
                                        this.branch_turn_at(at_seq, parent_message_id.clone(), cx);
                                    });
                                })
                                    as Rc<dyn Fn(&mut Window, &mut App)>
                            };
                            let interaction = TurnTailInteraction {
                                view: TurnTailViewModel {
                                    detailed_usage,
                                    fork_allowed,
                                    has_later_chat_node: *has_later_chat_node,
                                    ends_with_response: latest_tail_turn == Some(turn)
                                        && data.closing.is_some(),
                                    usage_open: usage_open_turns.contains(&turn),
                                    copied: copied_turn == Some(turn),
                                    now_ms,
                                },
                                copy_action,
                                branch_action,
                                usage_toggle,
                                locale: chat_locale,
                            };
                            render_row(&transcript_rows[index], Some(&interaction), cx)
                        }
                        _ => render_row(&transcript_rows[index], None, cx),
                    }
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .child(workflow_rows[index - chat_row_count].clone())
                        .into_any_element()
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
                        .child(self.composer(false, column, window, cx)),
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
        if self.workspace_dirty {
            self.workspace_dirty = false;
            let snapshot = self.workspace_snapshot.clone();
            self.workspace_browser.update(cx, |browser, cx| {
                browser.replace_snapshot(snapshot, cx);
            });
        }
        let (runtime_revision, central_events, remote_session_id) = {
            let runtime = self.runtime.read(cx);
            (
                runtime.revision,
                runtime.central_events(),
                runtime
                    .reference
                    .as_ref()
                    .map(|reference| reference.session_id().clone()),
            )
        };
        if let Some(session_id) = remote_session_id {
            if self.session_id.0 != session_id.as_str() {
                self.session_id = SessionId(session_id.as_str().to_owned());
                self.workflow_panels.clear();
                self.stats_open = ComposerStatsOpen::default();
                self.context_meter_open = false;
                self.usage_open_turns.clear();
                self.copied_turn = None;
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
        if runtime_revision != self.runtime_revision {
            if let Err(error) = self.central_engine.replace_window(central_events) {
                eprintln!("dsh-gpui: conversation engine rejected window: {error}");
            }
            self.runtime_revision = runtime_revision;
        }
        self.sync_workflow_panels(window, cx);
        self.start_terminal_pump(cx);

        let onboarding_active = {
            let runtime = self.runtime.read(cx);
            match runtime.sessions.as_ref() {
                Some(sessions) => {
                    let list = sessions.list_snapshot();
                    let retained_blank = list
                        .by_id
                        .values()
                        .find(|session| {
                            session.retained_by.get("mainView").copied().unwrap_or(0) > 0
                        })
                        .map(|session| session.blank);
                    blank_hero_onboarding_active(
                        list.phase == api::SessionListPhase::Ready,
                        retained_blank,
                    )
                }
                None => false,
            }
        };
        let onboarding_steps = self.settings_onboarding_registry.steps();
        let onboarding_step = self
            .settings_state
            .coordinate_onboarding(&onboarding_steps, onboarding_active)
            .map(|step| step.id.clone());
        if onboarding_step.as_deref() == Some("deepseek-official") {
            if self.deepseek_onboarding.is_none() {
                let explicit = self.settings_state.requested_onboarding.as_deref()
                    == Some("deepseek-official");
                let dialog = cx.new(|cx| {
                    NativeDeepSeekOnboarding::with_native_schema(
                        self.models_store.clone(),
                        self.models_host.clone(),
                        self.models_model_host.clone(),
                        false,
                        explicit,
                        window,
                        cx,
                    )
                });
                let subscription = cx.subscribe(&dialog, |this, _, _, cx| {
                    this.settings_state.complete_onboarding("deepseek-official");
                    this.deepseek_onboarding = None;
                    cx.notify();
                });
                if dialog.read(cx).finished() {
                    self.settings_state.complete_onboarding("deepseek-official");
                    self.deepseek_onboarding = None;
                } else {
                    self.deepseek_onboarding = Some((dialog, subscription));
                }
            }
        } else {
            self.deepseek_onboarding = None;
        }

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
            .capture_key_down(cx.listener(|_, _: &KeyDownEvent, _, cx| {
                if InputModality::set(cx, InputModality::Keyboard) {
                    cx.notify();
                }
            }))
            .capture_any_mouse_down(cx.listener(|_, _, _, cx| {
                if InputModality::set(cx, InputModality::Pointer) {
                    cx.notify();
                }
            }))
            .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.notify()));
        if columns.sidebar > 0.0 {
            root = root.child(self.sidebar(columns.sidebar, false, cx));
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
        root = root
            .child(self.open_toast.clone())
            .child(self.session_rename.clone())
            .child(self.archive_confirm.clone());
        if let Some((dialog, _)) = &self.deepseek_onboarding {
            root = root.child(dialog.clone());
        }
        if self.settings_state.open {
            let rows = self.settings_rows(cx);
            let active = self
                .settings_state
                .resolved_active(&rows)
                .map(str::to_owned);
            let body = self.settings_section_body(active.as_deref(), window, cx);
            root = root.child(settings_shell::render_settings_modal(
                &rows,
                active.as_deref(),
                Some(&self.settings_document),
                &self.settings_nav_scroll,
                &self.settings_options_scroll,
                body,
                cx.global::<Catalog>().locale(),
                &self.settings_dispatch,
                cx,
            ));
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
                        .child(self.sidebar(width, true, cx)),
                );
        }
        let account_overlay = self
            .account_ui
            .update(cx, |account, cx| account.render_shell_overlay(window, cx));
        root = root.child(account_overlay);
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
            KeyBinding::new("secondary-comma", OpenSettings, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);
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
                                handle.spawn(async move {
                                    let result = async {
                                        let (_, host) = backend.host().ok_or("backend host unavailable")?;
                                        let process = host.process().ok_or("backend process unavailable")?;
                                        let ready = process.ready().await.map_err(|e| e.to_string())?;
                                        let client = remote::HostUnaryClient::new(ready.url, ready.authentication_cookie);
                                        let workspace_remote = remote::NativeWorkspaceRemote::new(client.clone());
                                        let workspaces = Arc::new(workspace_api::ClientWorkspaceModel::new(Arc::new(workspace_remote)));
                                        let follow = remote::NativeWorkspaceFollowControl::start(client.clone(), workspaces.clone());
                                        let terminal_remote = Arc::new(remote::NativeTerminalRemote::new(client.clone()));
                                        let terminal_storage = terminal::FileKeyValueStorage::new(
                                            launch::instance_directory().join("terminal-client.json"),
                                        );
                                        let terminals = ClientTerminals::start(terminal_remote, terminal_storage);
                                        let remotes = remote::native_session_remotes(client.base_url(), client.cookie());
                                        let sessions = ClientSessions::new(remotes);
                                        let session_control = remote::NativeSessionControl::start(client.clone(), sessions.clone());
                                        for _ in 0..16 {
                                            if matches!(workspaces.snapshot().phase, WorkspaceListPhase::Ready) {
                                                break;
                                            }
                                            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                                        }
                                        let mut snapshot = workspaces.snapshot();
                                        let session_list = sessions.list_snapshot();
                                        if snapshot.items.is_empty() && session_list.ids.is_empty() {
                                            let _ = workspaces.initialize_default(None).await;
                                            snapshot = workspaces.snapshot();
                                        }
                                        let target = recent_workspace_id(&snapshot.items, &session_list);
                                        let id = if let Some(target) = target {
                                            connect_workspace_session(sessions.clone(), workspaces.clone(), target).await?
                                        } else {
                                            let cwd = std::env::current_dir().ok().map(|p| p.display().to_string());
                                            sessions.create(api::SessionCreateRequest {
                                                workspace_id: None,
                                                cwd,
                                                session_id: None,
                                                agent_preset: None,
                                            }).await.map_err(|e| e.to_string())?
                                        };
                                        Ok::<_, String>((sessions, workspaces, follow, session_control, id, terminals))
                                    }.await;
                                    let _ = tx.send(result);
                                });
                            }
                        }
                        created = created_rx.recv() => {
                            let Some(result) = created else { break };
                            match result {
                                Ok((sessions, workspaces, follow, session_control, id, terminals)) => {
                                    let _ = runtime.update(cx, |runtime, cx| {
                                        runtime.workspaces = Some(workspaces);
                                        runtime.workspace_follow = Some(follow);
                                        runtime.session_control = Some(session_control);
                                        cx.notify();
                                    });
                                    let _ = cx.update(|cx| {
                                        install_session_runtime(runtime.clone(), sessions, terminals, id, cx)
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
mod tests {
    use super::*;
    use dsh_api_terminal_controller::units::u004b::types::{
        TerminalCreateRequest, TerminalEnvironment, TerminalFrame, TerminalInput,
        TerminalRetentionFrame,
    };
    use dsh_api_terminal_controller::units::u004c::{
        MemoryKeyValueStorage, TerminalAttachmentStream, TerminalRemote,
    };

    struct FakeSessionNamespace;

    fn unavailable<T>() -> api::RemoteResult<T> {
        Err(api::RemoteFailure::internal(
            "test remote operation unavailable",
        ))
    }

    #[async_trait::async_trait]
    impl api::SessionNamespace for FakeSessionNamespace {
        async fn prompt(
            &self,
            _request: api::SessionPromptRequest,
            _signal: Option<api::CancelToken>,
        ) -> api::RemoteResult<api::SessionPromptValue> {
            unavailable()
        }

        async fn attachment(
            &self,
            _request: api::SessionAttachmentRequest,
        ) -> api::RemoteResult<api::SessionAttachmentValue> {
            unavailable()
        }

        async fn update_queue(
            &self,
            _request: api::SessionUpdateQueueRequest,
        ) -> api::RemoteResult<api::SessionUpdateQueueValue> {
            unavailable()
        }

        async fn cancel(
            &self,
            _request: api::SessionCancelRequest,
        ) -> api::RemoteResult<api::SessionCancelValue> {
            unavailable()
        }

        async fn rename(
            &self,
            _request: api::SessionRenameRequest,
        ) -> api::RemoteResult<api::SessionRenameValue> {
            unavailable()
        }

        async fn list(
            &self,
            _request: api::SessionListRequest,
        ) -> api::RemoteResult<api::SessionListValue> {
            unavailable()
        }

        async fn search(
            &self,
            _request: api::SessionSearchRequest,
            _signal: Option<api::CancelToken>,
        ) -> api::RemoteResult<api::SessionSearchValue> {
            unavailable()
        }

        async fn create(
            &self,
            _request: api::SessionCreateRequest,
        ) -> api::RemoteResult<api::SessionCreateValue> {
            unavailable()
        }

        async fn fork(
            &self,
            _request: api::SessionForkRequest,
        ) -> api::RemoteResult<api::SessionForkValue> {
            unavailable()
        }

        async fn projections(
            &self,
            _request: api::SessionProjectionsRequest,
            _signal: Option<api::CancelToken>,
        ) -> api::RemoteResult<Option<api::SessionProjectionsValue>> {
            unavailable()
        }
    }

    struct FakeSubagentsNamespace;

    #[async_trait::async_trait]
    impl api::SubagentsNamespace for FakeSubagentsNamespace {
        async fn prompt(
            &self,
            _request: api::remote::SubagentPromptRequest,
            _signal: Option<api::CancelToken>,
        ) -> api::RemoteResult<()> {
            unavailable()
        }

        async fn interrupt_by_user(
            &self,
            _child_session_id: api::SessionId,
        ) -> api::RemoteResult<()> {
            unavailable()
        }
    }

    struct FakeCommandsNamespace;

    #[async_trait::async_trait]
    impl api::CommandsNamespace for FakeCommandsNamespace {
        async fn execute(
            &self,
            _session_id: api::SessionId,
            _line: String,
            _args: Vec<Value>,
        ) -> api::RemoteResult<Option<Value>> {
            Ok(None)
        }
    }

    struct FakeEventStream;

    #[async_trait::async_trait]
    impl api::SessionEventStream for FakeEventStream {
        async fn open(&self, _options: api::remote::SessionPageOptions) -> api::RemoteResult<()> {
            tokio::time::sleep(Duration::from_millis(5)).await;
            Ok(())
        }

        async fn prepend(
            &self,
            _options: api::remote::SessionPrependOptions,
        ) -> api::RemoteResult<()> {
            Ok(())
        }

        fn buffer_older(
            &self,
            _entries: Vec<api::SessionEventLikeEntry>,
            _first_seq: i64,
            _has_more: bool,
        ) {
        }

        fn restart(&self) {}

        async fn dispose(&self) {}
    }

    struct FakeEventStreamFactory;

    impl api::SessionEventStreamFactory for FakeEventStreamFactory {
        fn create(
            &self,
            _address: api::SessionAddress,
            _publish: api::remote::JournalListener,
            _failed: api::remote::StreamFailureListener,
        ) -> Arc<dyn api::SessionEventStream> {
            Arc::new(FakeEventStream)
        }
    }

    struct FakeTerminalRemote;

    #[async_trait::async_trait]
    impl TerminalRemote for FakeTerminalRemote {
        async fn environment(
            &self,
            _session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
            _cancellation: &TerminalCancelToken,
        ) -> Result<TerminalEnvironment, String> {
            Err("test terminal remote operation unavailable".into())
        }

        async fn shells(
            &self,
            _session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
            _cancellation: &TerminalCancelToken,
        ) -> Result<Vec<HostTerminalShell>, String> {
            Err("test terminal remote operation unavailable".into())
        }

        async fn list(
            &self,
            _session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
        ) -> Result<Vec<WebTerminalInfo>, String> {
            Ok(Vec::new())
        }

        async fn create(
            &self,
            _session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
            _request: TerminalCreateRequest,
            _cancellation: &TerminalCancelToken,
        ) -> Result<WebTerminalInfo, String> {
            Err("test terminal remote operation unavailable".into())
        }

        fn attach(
            &self,
            _session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
            _id: &dsh_api_terminal_controller::units::u004b::types::WebTerminalId,
            _cancellation: TerminalCancelToken,
        ) -> TerminalAttachmentStream {
            let (_frames, receiver) =
                tokio::sync::mpsc::unbounded_channel::<Result<TerminalFrame, String>>();
            let (sender, _inputs) = tokio::sync::mpsc::unbounded_channel::<TerminalInput>();
            TerminalAttachmentStream::new(receiver, sender)
        }

        fn retain(
            &self,
            _session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
            _id: &dsh_api_terminal_controller::units::u004b::types::WebTerminalId,
            _cancellation: TerminalCancelToken,
        ) -> dsh_api_terminal_controller::units::u004c::remote::RemoteOutput<TerminalRetentionFrame>
        {
            let (_sender, receiver) = tokio::sync::mpsc::unbounded_channel();
            receiver
        }

        fn watch(
            &self,
            _session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
            _cancellation: TerminalCancelToken,
        ) -> dsh_api_terminal_controller::units::u004c::remote::RemoteOutput<Vec<WebTerminalInfo>>
        {
            let (_sender, receiver) = tokio::sync::mpsc::unbounded_channel();
            receiver
        }

        async fn rename(
            &self,
            _session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
            _id: &dsh_api_terminal_controller::units::u004b::types::WebTerminalId,
            _title: &str,
        ) -> Result<(), String> {
            Err("test terminal remote operation unavailable".into())
        }

        async fn close(
            &self,
            _session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
            _id: &dsh_api_terminal_controller::units::u004b::types::WebTerminalId,
        ) -> Result<(), String> {
            Err("test terminal remote operation unavailable".into())
        }
    }

    fn session_summary(id: &str) -> api::SessionSummary {
        api::SessionSummary {
            agent_available: true,
            format_status: None,
            session_id: api::SessionId::new(id),
            updated_at: 0,
            running: false,
            blank: false,
            parent_session_id: None,
            origin: None,
            cwd: None,
            projections: None,
        }
    }

    fn test_sessions() -> Arc<ClientSessions> {
        let sessions = ClientSessions::new(api::SessionRemotes {
            session: Arc::new(FakeSessionNamespace),
            subagents: Arc::new(FakeSubagentsNamespace),
            commands: Arc::new(FakeCommandsNamespace),
            event_streams: Arc::new(FakeEventStreamFactory),
        });
        sessions.handle_session_added(session_summary("session-a"));
        sessions.handle_session_added(session_summary("session-b"));
        sessions
    }

    fn append_marker(source: &api::MutableSessionEventSource, marker: &str, seq: i64) {
        source.append(api::SessionEventLikeEntry::Event(api::SessionWireEvent {
            event_type: "test/marker".into(),
            seq,
            time: seq,
            data: json!({ "marker": marker }),
            ignorable: None,
            source_event_seqs: None,
            surface_op: None,
        }));
    }

    fn markers(runtime: &Entity<ChatRuntime>, cx: &mut gpui::TestAppContext) -> Vec<String> {
        runtime.update(cx, |runtime, _| {
            runtime
                .entries
                .iter()
                .filter_map(|entry| {
                    entry
                        .as_event()
                        .and_then(|event| event.data.get("marker"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .collect()
        })
    }

    fn advance_poll(cx: &mut gpui::TestAppContext) {
        cx.executor().advance_clock(Duration::from_millis(150));
        cx.run_until_parked();
    }

    fn wait_for_reference(
        cx: &mut gpui::TestAppContext,
        runtime: &Entity<ChatRuntime>,
        id: api::SessionId,
    ) {
        for _ in 0..100 {
            cx.run_until_parked();
            if runtime.update(cx, |runtime, _| {
                runtime
                    .reference
                    .as_ref()
                    .is_some_and(|reference| reference.session_id() == &id)
            }) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let state = runtime.update(cx, |runtime, _| {
            (
                runtime.active_session_id.as_ref().map(ToString::to_string),
                runtime.error.clone(),
                runtime.entries.len(),
            )
        });
        panic!("timed out waiting for session reference {id}: {state:?}");
    }

    #[gpui::test]
    async fn session_switch_cancels_stale_transcript_poller(cx: &mut gpui::TestAppContext) {
        let tokio_runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let _tokio_guard = tokio_runtime.enter();
        let sessions = test_sessions();
        let terminals = ClientTerminals::start(
            Arc::new(FakeTerminalRemote),
            Arc::new(MemoryKeyValueStorage::new()),
        );
        let runtime = cx.update(|cx| cx.new(|_| ChatRuntime::default()));
        let session_a = api::SessionId::new("session-a");
        let session_b = api::SessionId::new("session-b");

        cx.update(|cx| {
            install_session_runtime(
                runtime.clone(),
                sessions.clone(),
                terminals.clone(),
                session_a.clone(),
                cx,
            )
        });
        wait_for_reference(cx, &runtime, session_a.clone());
        let events_a = sessions
            .binding(&session_a)
            .expect("session-a binding")
            .event_source;
        append_marker(&events_a, "a1", 1);
        advance_poll(cx);
        assert_eq!(markers(&runtime, cx), vec!["a1"]);

        cx.update(|cx| {
            install_session_runtime(
                runtime.clone(),
                sessions.clone(),
                terminals.clone(),
                session_b.clone(),
                cx,
            )
        });
        wait_for_reference(cx, &runtime, session_b.clone());
        let events_b = sessions
            .binding(&session_b)
            .expect("session-b binding")
            .event_source;
        append_marker(&events_b, "b1", 1);
        advance_poll(cx);
        assert_eq!(markers(&runtime, cx), vec!["b1"]);

        append_marker(&events_a, "stale-a", 2);
        advance_poll(cx);
        assert_eq!(markers(&runtime, cx), vec!["b1"]);
        runtime.update(cx, |runtime, _| {
            runtime.reference = None;
            runtime.session = None;
            runtime.session_install_task = None;
            runtime.session_poll_task = None;
        });
    }
}
