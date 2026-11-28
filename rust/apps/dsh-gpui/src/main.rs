//! Native GPUI shell for DeepSeek Harness: AppFrame columns, sidebar, conversation and composer.

mod launch;
mod remote;
mod resilience;
mod terminal;
mod workspace_files;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use dsh_api_session_controller::units::u003::{
    self as api, BeginSubmissionInput, ClientSessions, PromptMode, SessionReference, SessionTarget,
};
use dsh_client_central_workflows::{
    CentralConversationEngine, CentralEvent, CentralWorkflowEffects, DefinitionRegistry,
    register_central_definitions,
};
use dsh_client_ui_agent_preset::units::u154a::AgentPresetCopy;
use dsh_client_ui_chat::units::u115a::{
    locale::t as chat_copy,
    transcript::{Row, render_row, rows},
};
use dsh_client_ui_conversation::units::u117a::assembler::{
    ConversationAssembler, ConversationSnapshot, Event,
};
use dsh_client_ui_conversation::units::u117a::records::{ConversationNode, content_text};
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
use dsh_client_ui_settings_account::units::u152c::locales::copy as account_copy;
use dsh_client_ui_settings_general::units::u158a::{
    self as settings_shell, ConnectionIndicatorState, DesktopUpdateView, SettingsDocumentState,
    SettingsSectionRow, SettingsShellState,
};
use dsh_client_ui_settings_models::units::u155b::ModelsCopy;
use dsh_client_ui_settings_session_log::units::u152c::{
    UploadForm, UploadFormSnapshot, UploadPreference, UploadToast,
};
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
    SidebarRightController, SidebarRightView, occurrence_key,
};
use dsh_client_ui_sidebar_terminal::units::u168c::{
    TerminalPhase, TerminalProcessState, TerminalStatus, TerminalViewState, fit_grid,
    status_locale_key, terminal_copy, terminal_status,
};
use dsh_client_ui_theme::units::u138a::{ThemeRuntime, ThemeSettings, ThemeSettingsStore};
use dsh_client_ui_theme::units::u138b::{AppearanceRow, FontSettingsGroup};
use dsh_client_ui_workflow_run::units::u156c::{SessionId, SubagentAddress, WorkflowRunPanel};
use dsh_client_ui_workspace::units::u163a::stores::SessionGroupBy;
use dsh_client_ui_workspace::units::u163a::tree::{SearchResultNode, SessionNode};
use dsh_client_ui_workspace::units::u163a::{
    WorkspaceBrowser, WorkspaceBrowserEvent, WorkspaceBrowserSnapshot,
};
use dsh_host::supervisor::{BackendController, ProcessBackend};
use dsh_ui_prelude::components::{icon_button, list_scroll_area, scroll_area, truncated};
use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::gpui::{
    self, App, Application, ClipboardItem, Context, Div, ElementId, Entity, ExternalPaths,
    FocusHandle, Focusable, FontWeight, KeyBinding, KeyDownEvent, ListAlignment, ListState,
    MouseButton, ScrollHandle, SharedString, Subscription, Timer, Window, actions, div,
    linear_color_stop, linear_gradient, prelude::*, px, relative,
};
use dsh_ui_prelude::layout::{self, SidebarPresentation};
use dsh_ui_prelude::locale::ns;
use dsh_ui_prelude::metrics::{composer as cm, conversation as conv, radius, sidebar as sb};
use dsh_ui_prelude::window::{
    leading_chrome_clearance, main_window_options, windows_caption_controls,
};
use dsh_ui_prelude::{
    ActiveTheme, Appearance, Catalog, DshAssets, Elevation, FishLogo, FocusRing, InputModality,
    Locale, Localize, Platform, Theme, WindowDragRegion, icon,
};
use resilience::ResidencyLimits;
use serde_json::{Value, json};
use terminal::{ProcessState, TerminalManager, TerminalSnapshot, discover_shells};
use workspace_files::{
    BINARY_PREVIEW_BYTES, FileOperationKind, WorkspaceBackend, WorkspaceScan, available_open_apps,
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
        IncreaseFontSize,
        DecreaseFontSize,
        Quit
    ]
);

#[derive(Default)]
struct ChatRuntime {
    assembler: ConversationAssembler,
    entries: Vec<api::SessionEventLikeEntry>,
    session: Option<std::sync::Arc<api::Session>>,
    sessions: Option<std::sync::Arc<ClientSessions>>,
    reference: Option<SessionReference>,
    error: Option<String>,
    revision: u64,
}

fn runtime_event(entry: &api::SessionEventLikeEntry) -> Event {
    match entry {
        api::SessionEventLikeEntry::Event(event) => Event {
            kind: event.event_type.clone(),
            seq: event.seq.max(0) as u64,
            time: event.time,
            data: event.data.clone(),
        },
        api::SessionEventLikeEntry::Transient(event) => Event {
            kind: event.event_type.clone(),
            seq: event.seq.max(0.0) as u64,
            time: event.time,
            data: serde_json::json!({
                "attemptId": event.data.attempt_id,
                "turn": event.data.turn,
                "step": event.data.step,
                "chunk": event.data.chunk,
            }),
        },
    }
}

fn runtime_central_event(entry: &api::SessionEventLikeEntry) -> CentralEvent {
    let event = runtime_event(entry);
    CentralEvent {
        type_name: event.kind,
        seq: event.seq,
        time: event.time,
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
    fn snapshot(&self) -> ConversationSnapshot {
        self.assembler.snapshot()
    }

    fn rebuild(&mut self) {
        self.assembler = ConversationAssembler::default();
        for entry in &self.entries {
            self.assembler.apply(&runtime_event(entry));
        }
    }

    fn replace_entries(&mut self, entries: Vec<api::SessionEventLikeEntry>) {
        self.entries = entries;
        self.rebuild();
        self.revision = self.revision.saturating_add(1);
    }

    fn central_events(&self) -> Vec<CentralEvent> {
        self.entries.iter().map(runtime_central_event).collect()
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
    session_id: api::SessionId,
    cx: &mut App,
) {
    let Ok(reference) = sessions.retain(
        SessionTarget::Session(session_id),
        "dsh-gpui central chat",
        vec!["chat".into()],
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
    cx.spawn(async move |cx| match reference.ready().await {
        Ok(binding) => {
            let source = binding.event_source.clone();
            let initial = source.snapshot().entries.clone();
            let _ = entity.update(cx, |runtime, cx| {
                runtime.reference = Some(reference);
                runtime.session = Some(binding.session.clone());
                runtime.sessions = Some(sessions.clone());
                runtime.replace_entries(initial);
                cx.notify();
            });
            let source = binding.event_source.clone();
            cx.spawn(async move |cx| {
                let mut revision = 0;
                loop {
                    gpui::Timer::after(std::time::Duration::from_millis(100)).await;
                    let window = source.snapshot();
                    if window.revision == revision {
                        continue;
                    }
                    revision = window.revision;
                    let entries = window.entries.clone();
                    if entity
                        .update(cx, |runtime, cx| {
                            runtime.replace_entries(entries);
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        Err(error) => {
            let _ = entity.update(cx, |runtime, cx| {
                runtime.error = Some(error);
                cx.notify();
            });
        }
    })
    .detach();
}

fn row_resident_bytes(row: &Row) -> usize {
    let text_bytes = match row {
        Row::User { text, .. }
        | Row::Assistant { text, .. }
        | Row::Reasoning { text, .. }
        | Row::Notice { text, .. }
        | Row::Error { text, .. } => text.len(),
        Row::Process { title, running, .. } => {
            title.len() + running.as_ref().map_or(0, String::len)
        }
    };
    std::mem::size_of::<Row>() + text_bytes
}

#[derive(Clone)]
struct HostBridge {
    backend: Option<Arc<BackendController<ProcessBackend>>>,
    runtime: tokio::runtime::Handle,
}

#[derive(Debug)]
struct HostEvent {
    method: &'static str,
    result: Result<Value, String>,
}

#[derive(Debug)]
enum ShellEvent {
    Host(HostEvent),
    ThemeWrite {
        field: String,
        value: Value,
    },
    ThemeSnapshot(dsh_client_ui_theme::units::u138a::ThemeSnapshot),
    SessionLogWrite {
        enabled: bool,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
}

struct NativeThemeSettingsStore {
    events: mpsc::Sender<ShellEvent>,
}

impl ThemeSettingsStore for NativeThemeSettingsStore {
    fn snapshot(&self) -> Option<ThemeSettings> {
        None
    }

    fn set_field(&self, field: &str, value: Value) -> Result<(), String> {
        self.events
            .send(ShellEvent::ThemeWrite {
                field: field.to_owned(),
                value,
            })
            .map_err(|_| "theme settings event channel is closed".to_owned())
    }

    fn subscribe(&self, _listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync> {
        Box::new(|| {})
    }
}

struct NativeUploadForm {
    events: mpsc::Sender<ShellEvent>,
    executor: gpui::ForegroundExecutor,
}

impl UploadForm for NativeUploadForm {
    fn set_enabled(&self, enabled: bool) -> gpui::Task<dsh_ui_prelude::anyhow::Result<bool>> {
        let (reply, rx) = tokio::sync::oneshot::channel();
        if self
            .events
            .send(ShellEvent::SessionLogWrite { enabled, reply })
            .is_err()
        {
            return gpui::Task::ready(Err(dsh_ui_prelude::anyhow::anyhow!(
                "session-log settings channel is closed"
            )));
        }
        self.executor.spawn(async move {
            rx.await
                .map_err(|_| dsh_ui_prelude::anyhow::anyhow!("session-log write was dropped"))
        })
    }
}

#[derive(Debug)]
struct QueuedSettingMutation {
    ns: String,
    key: String,
    value: Value,
    completion: Option<tokio::sync::oneshot::Sender<bool>>,
}

impl HostBridge {
    fn spawn_rpc(&self, method: &'static str, args: Vec<Value>, events: mpsc::Sender<ShellEvent>) {
        let Some(backend) = self.backend.clone() else {
            let _ = events.send(ShellEvent::Host(HostEvent {
                method,
                result: Err("desktop backend is unavailable".into()),
            }));
            return;
        };
        self.runtime.spawn(async move {
            let result = host_rpc(&backend, method, args).await;
            let _ = events.send(ShellEvent::Host(HostEvent { method, result }));
        });
    }
}

async fn host_rpc(
    backend: &Arc<BackendController<ProcessBackend>>,
    method: &str,
    args: Vec<Value>,
) -> Result<Value, String> {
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
        Err(result
            .get("error")
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("remote settings call failed")
            .to_owned())
    }
}

fn action_cards_copy(locale: Locale, key: &str) -> &'static str {
    let row = match key {
        "settings.title" => [
            "Personalized recommendations",
            "个性化推荐",
            "パーソナライズされたおすすめ",
            "Recomendaciones personalizadas",
            "Recommandations personnalisées",
            "Personalisierte Empfehlungen",
            "Персональные рекомендации",
            "Recomendações personalizadas",
        ],
        "settings.description" => [
            "Shows recommendation cards below the answer for what you want from DSH",
            "针对你对 DSH 的个性化需求，在回答下方展示推荐卡片",
            "DSH に対するあなた個人のニーズに合わせて、回答の下におすすめカードを表示します",
            "Muestra tarjetas de recomendación debajo de la respuesta para tus necesidades personalizadas en DSH",
            "Affiche des cartes de recommandation sous la réponse pour vos besoins personnalisés dans DSH",
            "Zeigt für Ihre individuellen Anforderungen an DSH Empfehlungskarten unter der Antwort an",
            "Показывает карточки рекомендаций под ответом с учетом ваших индивидуальных потребностей в DSH",
            "Mostra cartões de recomendação abaixo da resposta para suas necessidades personalizadas no DSH",
        ],
        "settings.details" => [
            "When you want a page or small tool you can keep, it proposes a new personalized page, built in the background after you click Create; when you ask how to do something in this app or say a capability is missing, it recommends the built-in plugin that provides it, turned on when you click Enable.",
            "想要能长期使用的页面或小工具时，提议新增个性化页面，点击创建后在后台生成；问到本应用怎么做某件事或缺少某项能力时，推荐对应的内置插件，点击启用后开启。",
            "長く使えるページや小さなツールが欲しいときは新しいパーソナルページを提案し、「作成」をクリックするとバックグラウンドで生成します。このアプリで何かをする方法を尋ねたときや機能が足りないと言ったときは、それを提供する内蔵プラグインを推薦し、「有効にする」をクリックすると有効になります。",
            "Cuando quieres una página o una pequeña herramienta para conservar, propone una nueva página personalizada, que se genera en segundo plano al hacer clic en Crear; cuando preguntas cómo hacer algo en esta aplicación o dices que falta una función, recomienda el complemento integrado que la ofrece, que se activa al hacer clic en Habilitar.",
            "Lorsque vous voulez une page ou un petit outil à conserver, propose une nouvelle page personnalisée, générée en arrière-plan après un clic sur Créer ; lorsque vous demandez comment faire quelque chose dans cette application ou signalez qu’une fonctionnalité manque, recommande le plugin intégré qui la fournit, activé lorsque vous cliquez sur Activer.",
            "Wenn Sie eine Seite oder ein kleines Tool zur dauerhaften Nutzung möchten, wird eine neue personalisierte Seite vorgeschlagen, die nach einem Klick auf Erstellen im Hintergrund erstellt wird; wenn Sie fragen, wie etwas in dieser App geht, oder sagen, dass eine Funktion fehlt, wird das integrierte Plugin empfohlen, das sie bereitstellt, und nach einem Klick auf Aktivieren eingeschaltet.",
            "Когда вам нужна страница или небольшой инструмент для постоянного использования, предлагает новую персональную страницу, которая создается в фоне после нажатия «Создать»; когда вы спрашиваете, как что-то сделать в этом приложении, или говорите, что не хватает какой-то возможности, рекомендует встроенный плагин, который ее предоставляет, и включает его после нажатия «Включить».",
            "Quando você quer uma página ou uma pequena ferramenta para manter, propõe uma nova página personalizada, gerada em segundo plano depois que você clica em Criar; quando você pergunta como fazer algo neste aplicativo ou diz que falta um recurso, recomenda o plug-in integrado que o oferece, ativado quando você clica em Ativar.",
        ],
        "settings.detailsLabel" => [
            "About personalized recommendations",
            "个性化推荐说明",
            "パーソナライズされたおすすめについて",
            "Acerca de las recomendaciones personalizadas",
            "À propos des recommandations personnalisées",
            "Über personalisierte Empfehlungen",
            "О персональных рекомендациях",
            "Sobre as recomendações personalizadas",
        ],
        "settings.error" => [
            "Could not save. Please try again.",
            "保存失败，请重试",
            "保存できませんでした。再試行してください。",
            "No se pudo guardar. Por favor inténtalo de nuevo.",
            "Impossible d'enregistrer. Veuillez réessayer.",
            "Konnte nicht gespeichert werden. Bitte versuchen Sie es erneut.",
            "Не удалось сохранить. Пожалуйста, попробуйте еще раз.",
            "Não foi possível salvar. Por favor, tente novamente.",
        ],
        _ => return "",
    };
    row[Locale::ALL
        .iter()
        .position(|candidate| *candidate == locale)
        .unwrap_or(0)]
}

fn parse_permission_catalog(value: Value) -> Result<permission_domain::Catalog, String> {
    let presets = |key: &str| -> Result<Vec<PermissionPreset>, String> {
        value
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("permission catalog missing {key}"))?
            .iter()
            .map(|preset| {
                Ok(PermissionPreset {
                    value: preset
                        .get("value")
                        .or_else(|| preset.get("id"))
                        .and_then(Value::as_str)
                        .ok_or_else(|| "permission preset missing value".to_owned())?
                        .to_owned(),
                    name: preset
                        .get("name")
                        .or_else(|| preset.get("label"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    description: preset
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                })
            })
            .collect()
    };
    let session_options = presets("options").or_else(|_| presets("sessionOptions"))?;
    let default_options = presets("defaultOptions")?;
    let default_preset = value
        .get("defaultPreset")
        .and_then(Value::as_str)
        .ok_or_else(|| "permission catalog missing defaultPreset".to_owned())?
        .to_owned();
    Ok(permission_domain::Catalog {
        session_options,
        default_options,
        default_preset,
    })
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
    settings_document: SettingsDocumentState,
    settings_desktop_update: DesktopUpdateView,
    settings_nav_scroll: ScrollHandle,
    settings_options_scroll: ScrollHandle,
    settings_dispatch: settings_shell::Dispatch,
    host_bridge: HostBridge,
    host_events: mpsc::Sender<ShellEvent>,
    settings_values: BTreeMap<String, Value>,
    settings_loading: bool,
    settings_writable: bool,
    settings_error: Option<String>,
    settings_write_queue: VecDeque<QueuedSettingMutation>,
    settings_write_active_ns: Option<String>,
    settings_write_completion: Option<tokio::sync::oneshot::Sender<bool>>,
    session_log_preference: Entity<UploadPreference>,
    session_log_toast: Entity<UploadToast>,
    theme_runtime: Arc<ThemeRuntime>,
    theme_appearance_row: Entity<AppearanceRow>,
    theme_font_group: Entity<FontSettingsGroup>,
    permission_directory: PermissionDirectory<String>,
    permission_connection_generation: u64,
    permission_picker: Entity<PermissionPicker>,
    permission_read: Option<permission_domain::Read>,
    permission_mutation: Option<PermissionMutation>,
    selector_open: Option<&'static str>,
    transcript_view_mode: String,
    collapse_timing: String,
    folded_replies: String,
    performance_usage: String,
    link_opening: String,
    busy_enter: String,
    action_cards_enabled: bool,
    action_cards_busy: bool,
    action_cards_failed: bool,
    action_cards_write_generation: u64,
    action_cards_details_open: bool,
    developer_tools_failed: bool,
    agent_presets: Option<Value>,
    plugin_bundles: Option<Value>,
    connection_indicator: Option<ConnectionIndicatorState>,
    developer_tools: bool,
    session_log_upload: bool,
    sidebar_width: f32,
    last_viewport: f32,
    composer: Entity<ComposerInput>,
    workspace_browser: Entity<WorkspaceBrowser>,
    right_sidebar: Entity<SidebarRightView>,
    workspace_snapshot: WorkspaceBrowserSnapshot,
    workspace_dirty: bool,
    toggle_focus: FocusHandle,
    new_session_focus: FocusHandle,
    terminal_focus: FocusHandle,
    terminal_sidebar: SidebarRightController,
    terminal_manager: TerminalManager,
    terminal_shells: Vec<terminal::TerminalShell>,
    terminal_selected_shell: Option<String>,
    terminal_error: Option<String>,
    terminal_scroll: ScrollHandle,
    terminal_pump_started: bool,
    runtime: Entity<ChatRuntime>,
    runtime_revision: u64,
    transcript_list: ListState,
    transcript_limits: ResidencyLimits,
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
            let system = Appearance::from_window(window.appearance());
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
        let workspace_snapshot = WorkspaceBrowserSnapshot {
            empty: true,
            group_by: SessionGroupBy::Flat,
            ..WorkspaceBrowserSnapshot::default()
        };
        let workspace_browser =
            cx.new(|cx| WorkspaceBrowser::new(workspace_snapshot.clone(), false, window, cx));
        let mut right_controller = SidebarRightController::new("local-session");
        right_controller.hide();
        let right_sidebar = cx.new(|_| SidebarRightView::new(right_controller));
        let runtime_subscription = cx.observe(&runtime, |_, _, cx| cx.notify());
        let terminal_shutdown = cx.on_app_quit(|this, _| {
            this.terminal_manager.close_all();
            async move {}
        });
        let workspace_events = cx.subscribe(&workspace_browser, |this, _, event, cx| {
            match event {
                WorkspaceBrowserEvent::NewSession => this.reset_session(cx),
                WorkspaceBrowserEvent::SetGroupExpanded { key, expanded } => {
                    this.set_workspace_group_expanded(key, *expanded, cx);
                }
                WorkspaceBrowserEvent::OpenSession(session) => {
                    this.select_workspace_session(session, cx);
                }
                WorkspaceBrowserEvent::SearchChanged(query) => {
                    this.search_workspace_sessions(query, cx);
                }
                WorkspaceBrowserEvent::ArchivedSessionRequested(_)
                | WorkspaceBrowserEvent::AddWorkspace
                | WorkspaceBrowserEvent::ClearSearch => {}
            }
            cx.notify();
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
        let settings_entity = entity;
        let settings_dispatch: settings_shell::Dispatch = Rc::new(move |gesture, _window, cx| {
            let _ =
                settings_entity.update(cx, |this, cx| this.handle_settings_gesture(gesture, cx));
        });
        let locale = cx.global::<Catalog>().locale();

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
        let theme_store = Arc::new(NativeThemeSettingsStore {
            events: host_events.clone(),
        });
        let theme_runtime = ThemeRuntime::new(
            Some(theme_store),
            matches!(
                window.appearance(),
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            ),
            None,
        );
        let theme_events = host_events.clone();
        let _theme_subscription = theme_runtime.subscribe(move |snapshot| {
            let _ = theme_events.send(ShellEvent::ThemeSnapshot(snapshot));
        });
        std::mem::forget(_theme_subscription);
        let theme_appearance_row =
            cx.new(|cx| AppearanceRow::new(theme_runtime.clone(), locale.code(), cx));
        let theme_font_group =
            cx.new(|cx| FontSettingsGroup::new(theme_runtime.clone(), locale.code(), window, cx));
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
            this.permission_mutation = Some(mutation.clone());
            this.persist_setting("permission", "defaultPreset", json!(mutation.preset));
            cx.notify();
        });
        let upload_form = Rc::new(NativeUploadForm {
            events: host_events.clone(),
            executor: cx.foreground_executor().clone(),
        });
        let session_log_preference = cx.new(|cx| UploadPreference::new(upload_form, cx));
        let session_log_toast =
            cx.new(|cx| UploadToast::new(session_log_preference.clone(), false, cx));
        let session_log_events = cx.observe(&session_log_preference, |_, _, cx| cx.notify());
        let mut this = Self {
            sidebar_open,
            sidebar_state,
            sidebar_panels,
            sidebar_dispatch,
            settings_state: SettingsShellState::default(),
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
            settings_write_queue: VecDeque::new(),
            settings_write_active_ns: None,
            settings_write_completion: None,
            session_log_preference,
            session_log_toast,
            theme_runtime,
            theme_appearance_row,
            theme_font_group,
            permission_directory: PermissionDirectory::default(),
            permission_connection_generation: 1,
            permission_picker,
            permission_read: None,
            permission_mutation: None,
            selector_open: None,
            transcript_view_mode: "detailed".into(),
            collapse_timing: "completion".into(),
            folded_replies: "all".into(),
            performance_usage: "detailed".into(),
            link_opening: "sidebar".into(),
            busy_enter: "queue".into(),
            action_cards_enabled: true,
            action_cards_busy: false,
            action_cards_failed: false,
            action_cards_write_generation: 0,
            action_cards_details_open: false,
            developer_tools_failed: false,
            agent_presets: None,
            plugin_bundles: None,
            connection_indicator: Some(ConnectionIndicatorState::Connecting),
            developer_tools: false,
            session_log_upload: false,
            sidebar_width: layout::SIDEBAR_DEFAULT,
            last_viewport: f32::from(window.viewport_size().width),
            composer,
            workspace_browser,
            right_sidebar,
            workspace_snapshot,
            workspace_dirty: false,
            toggle_focus: cx.focus_handle().tab_index(1).tab_stop(true),
            new_session_focus: cx.focus_handle().tab_index(2).tab_stop(true),
            terminal_focus: cx.focus_handle().tab_index(4).tab_stop(true),
            terminal_sidebar: SidebarRightController::new("gpui-local"),
            terminal_manager: TerminalManager::default(),
            terminal_shells: discover_shells(),
            terminal_selected_shell: None,
            terminal_error: None,
            terminal_scroll: ScrollHandle::new(),
            terminal_pump_started: false,
            runtime,
            runtime_revision: 0,
            transcript_list: ListState::new(0, ListAlignment::Bottom, px(600.0)),
            transcript_limits: ResidencyLimits::default(),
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
                composer_events,
                workspace_events,
                runtime_subscription,
                terminal_shutdown,
                files_events,
                document_events,
                permission_events,
                session_log_events,
            ],
        };
        this.refresh_workspace(cx);
        this.load_open_apps(cx);
        this.start_workspace_polling(cx);
        this.start_host_listener(host_rx, cx);
        this.request_settings_describe();
        this.request_permission_catalog();
        this
    }

    fn start_host_listener(&mut self, rx: mpsc::Receiver<ShellEvent>, cx: &mut Context<Self>) {
        cx.spawn(async move |entity, cx| {
            loop {
                let mut events = Vec::new();
                while let Ok(event) = rx.try_recv() {
                    events.push(event);
                }
                if !events.is_empty() {
                    let _ = entity.update(cx, |this, cx| {
                        for event in events {
                            this.apply_shell_event(event, cx);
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

    fn apply_shell_event(&mut self, event: ShellEvent, cx: &mut Context<Self>) {
        match event {
            ShellEvent::Host(event) => self.apply_host_event(event, cx),
            ShellEvent::ThemeWrite { field, value } => {
                self.persist_setting("ui-theme", &field, value);
                self.sync_theme_rows(cx);
            }
            ShellEvent::ThemeSnapshot(snapshot) => {
                let preference = match snapshot.preference {
                    dsh_client_ui_theme::units::u138a::ThemePreference::Light => {
                        dsh_ui_prelude::ThemePreference::Light
                    }
                    dsh_client_ui_theme::units::u138a::ThemePreference::Dark => {
                        dsh_ui_prelude::ThemePreference::Dark
                    }
                    dsh_client_ui_theme::units::u138a::ThemePreference::System => {
                        dsh_ui_prelude::ThemePreference::System
                    }
                };
                cx.update_global::<Theme, _>(|theme, cx| {
                    theme.set_preference(preference);
                    let mut typography =
                        dsh_ui_prelude::theme::Typography::for_platform(theme.platform);
                    typography.resolve_installed(cx);
                    typography.content_font_size = snapshot.font_sizes.text as f32;
                    typography.code_font_size = snapshot.font_sizes.code as f32;
                    if !snapshot.font_families.text.is_empty() {
                        typography.text_family = snapshot.font_families.text.clone().into();
                    }
                    if !snapshot.font_families.code.is_empty() {
                        typography.code_family = snapshot.font_families.code.clone().into();
                    }
                    theme.typography = typography;
                });
                self.terminal_manager.set_font(
                    if snapshot.font_families.terminal.is_empty() {
                        None
                    } else {
                        Some(snapshot.font_families.terminal.clone())
                    },
                    Some(snapshot.font_sizes.terminal),
                );
            }
            ShellEvent::SessionLogWrite { enabled, reply } => {
                self.persist_setting_with_completion(
                    "session-log-deepseek",
                    "enabled",
                    json!(enabled),
                    Some(reply),
                );
            }
        }
    }

    fn apply_host_event(&mut self, event: HostEvent, cx: &mut Context<Self>) {
        match event.method {
            "settings/describe" => {
                self.settings_loading = false;
                match event.result {
                    Ok(value) => {
                        if self.connection_indicator.is_some() {
                            self.permission_connection_generation += 1;
                            self.request_permission_catalog();
                        }
                        self.connection_indicator = None;
                        self.apply_settings_describe(&value, cx);
                        self.pump_settings_writes();
                    }
                    Err(error) => {
                        self.connection_indicator = Some(ConnectionIndicatorState::Disconnected);
                        self.settings_error = Some(error.clone());
                        self.settings_document.apply_describe(None, Some(error));
                    }
                }
            }
            "settings/mutate" => {
                let active_ns = self.settings_write_active_ns.take();
                let completion = self.settings_write_completion.take();
                match event.result {
                    Ok(value) => {
                        self.settings_error = None;
                        if let Some(ns) = value.get("ns").and_then(Value::as_str) {
                            self.settings_values.insert(ns.to_owned(), value.clone());
                            self.apply_settings_namespace(ns, cx);
                            if active_ns.as_deref() == Some("permission")
                                && let Some(mutation) = self.permission_mutation.clone()
                            {
                                self.permission_picker
                                    .update(cx, |picker, cx| picker.settle(&mutation, cx));
                                self.permission_mutation = None;
                            }
                            if active_ns.as_deref() == Some("ui-settings") {
                                self.developer_tools_failed = false;
                                self.track_developer_tools_toggle();
                            }
                        }
                    }
                    Err(error) => {
                        self.settings_error = Some(error);
                        if active_ns.as_deref() == Some("permission")
                            && let Some(mutation) = self.permission_mutation.clone()
                        {
                            self.permission_picker
                                .update(cx, |picker, cx| picker.settle(&mutation, cx));
                            self.permission_mutation = None;
                        }
                        if active_ns.as_deref() == Some("ui-settings") {
                            self.developer_tools_failed = true;
                        }
                        self.request_settings_describe();
                    }
                }
                if let Some(completion) = completion {
                    let _ = completion.send(self.settings_error.is_none());
                }
                self.pump_settings_writes();
            }
            "permissionPresets/catalog" => {
                if let Some(read) = self.permission_read {
                    let accepted = self
                        .permission_directory
                        .settle(read, event.result.and_then(parse_permission_catalog));
                    if accepted {
                        self.project_permission_picker(cx);
                    }
                }
            }
            "settings/openSettingsDocument" => {
                self.settings_document
                    .finish_open(event.result.err().map(Into::into));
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
                    self.apply_settings_namespace(ns, cx);
                }
            }
        }
        self.project_permission_picker(cx);
        self.sync_theme_rows(cx);
        self.refresh_permission_catalog();
        self.sync_session_log_form(cx);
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
    }

    fn setting(&self, ns: &str, key: &str) -> Option<&Value> {
        self.settings_values.get(ns)?.get("value")?.get(key)
    }

    fn persist_setting(&mut self, ns: &str, key: &str, value: Value) {
        if !self.settings_writable {
            return;
        }
        self.persist_setting_with_completion(ns, key, value, None);
    }

    fn persist_setting_with_completion(
        &mut self,
        ns: &str,
        key: &str,
        value: Value,
        completion: Option<tokio::sync::oneshot::Sender<bool>>,
    ) {
        if !self.settings_writable {
            if let Some(completion) = completion {
                let _ = completion.send(false);
            }
            return;
        }
        self.settings_write_queue.push_back(QueuedSettingMutation {
            ns: ns.to_owned(),
            key: key.to_owned(),
            value,
            completion,
        });
        self.pump_settings_writes();
    }

    fn pump_settings_writes(&mut self) {
        if self.settings_write_active_ns.is_some() || self.settings_loading {
            return;
        }
        let Some(write) = self.settings_write_queue.pop_front() else {
            return;
        };
        let revision = self
            .settings_values
            .get(&write.ns)
            .and_then(|namespace| namespace.get("revision"))
            .and_then(Value::as_u64);
        let ops = json!([{ "op": "set", "path": [write.key], "value": write.value }]);
        let mut args = vec![json!(write.ns), ops];
        if let Some(revision) = revision {
            args.push(json!(revision));
        }
        self.settings_write_active_ns = Some(write.ns);
        self.settings_write_completion = write.completion;
        self.host_bridge
            .spawn_rpc("settings/mutate", args, self.host_events.clone());
    }

    fn settings_busy(&self, ns: &str) -> bool {
        self.settings_write_active_ns.as_deref() == Some(ns)
            || self.settings_write_queue.iter().any(|write| write.ns == ns)
    }

    fn namespace_served(&self, ns: &str) -> bool {
        self.settings_values.contains_key(ns)
    }

    fn namespace_writable(&self, ns: &str) -> bool {
        self.settings_values
            .get(ns)
            .and_then(|namespace| namespace.get("writable"))
            .and_then(Value::as_bool)
            .unwrap_or(self.settings_writable)
    }

    fn sync_session_log_form(&mut self, cx: &mut Context<Self>) {
        let served = self.namespace_served("session-log-deepseek");
        let snapshot = UploadFormSnapshot {
            served,
            ready: served && !self.settings_loading,
            writable: served && self.namespace_writable("session-log-deepseek"),
            enabled: if served {
                Some(self.session_log_upload)
            } else {
                None
            },
        };
        self.session_log_preference.update(cx, |preference, cx| {
            preference.update_form(snapshot, cx);
        });
    }

    fn sync_theme_rows(&mut self, cx: &mut Context<Self>) {
        let writable = self.namespace_writable("ui-theme") && !self.settings_busy("ui-theme");
        self.theme_appearance_row.update(cx, |row, cx| {
            row.set_writable(writable, cx);
        });
        self.theme_font_group.update(cx, |group, cx| {
            group.set_writable(writable, cx);
        });
    }

    fn apply_settings_namespace(&mut self, ns: &str, cx: &mut Context<Self>) {
        match ns {
            "ui-theme" => {
                if let Some(value) = self
                    .settings_values
                    .get(ns)
                    .and_then(|namespace| namespace.get("value"))
                    && let Ok(settings) = serde_json::from_value::<ThemeSettings>(value.clone())
                {
                    self.theme_runtime.adopt(settings);
                }
                self.sync_theme_rows(cx);
            }
            "ui-chat" => {
                self.transcript_view_mode = self
                    .setting(ns, "transcriptView")
                    .and_then(Value::as_str)
                    .unwrap_or("detailed")
                    .to_owned();
                self.collapse_timing = self
                    .setting(ns, "collapseTiming")
                    .and_then(Value::as_str)
                    .unwrap_or("completion")
                    .to_owned();
                self.folded_replies = self
                    .setting(ns, "foldedReplies")
                    .and_then(Value::as_str)
                    .unwrap_or("all")
                    .to_owned();
                self.performance_usage = self
                    .setting(ns, "performanceUsage")
                    .and_then(Value::as_str)
                    .unwrap_or("detailed")
                    .to_owned();
                self.link_opening = self
                    .setting(ns, "linkOpening")
                    .and_then(Value::as_str)
                    .unwrap_or("sidebar")
                    .to_owned();
            }
            "ui-conversation" => {
                self.busy_enter = self
                    .setting(ns, "busyEnter")
                    .and_then(Value::as_str)
                    .unwrap_or("queue")
                    .to_owned();
            }
            "ui-settings" => {
                self.developer_tools = self
                    .setting(ns, "enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            }
            "session-log-deepseek" => {
                self.session_log_upload = self
                    .setting(ns, "enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.sync_session_log_form(cx);
            }
            "action-cards" => {
                self.action_cards_enabled = self
                    .setting(ns, "enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
            }
            "permission" => self.project_permission_picker(cx),
            _ => {}
        }
    }

    fn request_permission_catalog(&mut self) {
        if let Some(read) = self
            .permission_directory
            .connect(Some(self.permission_connection_generation))
        {
            self.permission_read = Some(read);
            self.host_bridge.spawn_rpc(
                "permissionPresets/catalog",
                Vec::new(),
                self.host_events.clone(),
            );
        }
    }

    fn refresh_permission_catalog(&mut self) {
        if self.permission_directory.pending() {
            return;
        }
        if let Some(read) = self.permission_directory.changed() {
            self.permission_read = Some(read);
            self.host_bridge.spawn_rpc(
                "permissionPresets/catalog",
                Vec::new(),
                self.host_events.clone(),
            );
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
            .and_then(Value::as_u64);
        let writable = self.namespace_writable("permission");
        let catalog = self.permission_directory.value().cloned();
        let locale = cx.global::<Catalog>().locale();
        self.permission_picker.update(cx, |picker, cx| {
            picker.project(
                catalog,
                PermissionSurface::Settings {
                    configured,
                    revision: revision.unwrap_or(0),
                    writable,
                },
                locale,
                cx,
            );
        });
    }

    fn track_developer_tools_toggle(&self) {
        self.host_bridge.spawn_rpc(
            "productAnalytics/report",
            vec![json!({
                "eventName": "code_work_view_toggle",
                "attributes": { "is_enabled": self.developer_tools },
                "timestamp": chrono::Utc::now().timestamp_millis(),
            })],
            self.host_events.clone(),
        );
    }

    fn request_section_data(&mut self, section: &str) {
        match section {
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
            SidebarAction::CopyBuildVersion(_) => {}
        }
        cx.notify();
    }

    fn handle_settings_gesture(
        &mut self,
        gesture: settings_shell::Gesture,
        cx: &mut Context<Self>,
    ) {
        use settings_shell::Gesture as G;
        match gesture {
            G::Open => {
                self.settings_state.open();
                self.request_settings_describe();
            }
            G::Close => self.settings_state.close(),
            G::SelectSection(id) => {
                self.settings_state.select(id.clone());
                self.request_section_data(&id);
            }
            G::OpenSection(id) => {
                self.settings_state.open();
                self.request_section_data(&id);
                self.settings_state.select(id);
            }
            G::ToggleDeveloperTools(enabled) => {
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

    fn open_settings(&mut self, _: &OpenSettings, _: &mut Window, cx: &mut Context<Self>) {
        self.settings_state.open();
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

    fn reset_session(&mut self, cx: &mut Context<Self>) {
        self.composer.update(cx, |input, cx| {
            input.set_draft(Draft::new(""), cx);
            input.set_placeholder(cx.t(ns::CONVERSATION, "placeholder.hero"), cx);
        });
        let sessions = self.runtime.read(cx).sessions.clone();
        let Some(sessions) = sessions else {
            return;
        };
        let runtime_entity = self.runtime.clone();
        cx.spawn(async move |_, cx| {
            let cwd = std::env::current_dir()
                .ok()
                .map(|path| path.display().to_string());
            let result = sessions
                .create(api::SessionCreateRequest {
                    workspace_id: None,
                    cwd,
                    session_id: None,
                    agent_preset: None,
                })
                .await;
            match result {
                Ok(session_id) => {
                    let runtime_entity = runtime_entity.clone();
                    let sessions = sessions.clone();
                    let _ = cx.update(|cx| {
                        install_session_runtime(runtime_entity, sessions, session_id, cx)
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

    fn sync_workspace_sessions(&mut self, cx: &mut Context<Self>) {
        let Some(sessions) = self.runtime.read(cx).sessions.clone() else {
            return;
        };
        let list = sessions.list_snapshot();
        let mut flat = Vec::new();
        for id in &list.ids {
            let Some(summary) = list.by_id.get(id) else {
                continue;
            };
            flat.push(SessionNode {
                id: summary.id.as_str().to_owned(),
                title: summary.display_title.clone(),
                blank: summary.blank,
                running: summary.running,
                updated_at: summary.updated_at.max(0) as u64,
                cwd: summary.cwd.clone(),
                ..SessionNode::default()
            });
        }
        let empty = flat.is_empty();
        if self.workspace_snapshot.flat != flat || self.workspace_snapshot.empty != empty {
            self.workspace_snapshot.flat = flat;
            self.workspace_snapshot.groups.clear();
            self.workspace_snapshot.empty = empty;
            self.publish_workspace_snapshot(cx);
        }
    }

    fn search_workspace_sessions(&mut self, query: &str, cx: &mut Context<Self>) {
        let query = query.trim().to_lowercase();
        self.workspace_snapshot.searching = false;
        self.workspace_snapshot.search.has_more = false;
        if query.is_empty() {
            self.workspace_snapshot.search.items.clear();
        } else {
            self.workspace_snapshot.search.items = self
                .workspace_snapshot
                .flat
                .iter()
                .filter(|session| {
                    session.title.to_lowercase().contains(&query)
                        || session.id.to_lowercase().contains(&query)
                        || session
                            .cwd
                            .as_ref()
                            .is_some_and(|cwd| cwd.to_lowercase().contains(&query))
                })
                .map(|session| SearchResultNode {
                    id: session.id.clone(),
                    title: session.title.clone(),
                    workspace: session.cwd.clone().unwrap_or_default(),
                    running: session.running,
                    archived: session.archived,
                    ..SearchResultNode::default()
                })
                .collect();
        }
        self.publish_workspace_snapshot(cx);
    }

    fn publish_workspace_snapshot(&mut self, cx: &mut Context<Self>) {
        self.workspace_dirty = true;
        cx.notify();
    }

    fn set_workspace_group_expanded(&mut self, key: &str, expanded: bool, cx: &mut Context<Self>) {
        for group in &mut self.workspace_snapshot.groups {
            if group.key == key {
                group.expanded = expanded;
            }
        }
        self.publish_workspace_snapshot(cx);
    }

    fn select_workspace_session(&mut self, session: &str, cx: &mut Context<Self>) {
        self.workspace_snapshot.selected_session = Some(session.to_owned());
        self.publish_workspace_snapshot(cx);
        let Some(sessions) = self.runtime.read(cx).sessions.clone() else {
            return;
        };
        let runtime_entity = self.runtime.clone();
        let session_id = api::SessionId::new(session);
        cx.spawn(async move |_, cx| {
            let _ =
                cx.update(|cx| install_session_runtime(runtime_entity, sessions, session_id, cx));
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
        let shell = shell_path.or_else(|| self.terminal_selected_shell.clone());
        match self.terminal_manager.create(shell.as_deref(), 120, 32) {
            Ok(terminal_id) => {
                self.terminal_error = None;
                let key = self.terminal_sidebar.open_content(
                    "terminal",
                    Some(format!("sidebar://terminal/{terminal_id}")),
                    Some(terminal_id),
                    None,
                );
                self.terminal_sidebar.layout.primary.active = Some(key);
                window.focus(&self.terminal_focus);
            }
            Err(error) => {
                self.terminal_error = Some(error);
                self.terminal_sidebar.layout.expanded = true;
                self.terminal_sidebar.hidden = false;
            }
        }
        cx.notify();
    }

    fn terminal_id_for_key(&self, key: &str) -> Option<String> {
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
            return;
        }
        if let Some(secondary) = &mut self.terminal_sidebar.layout.secondary
            && secondary.tabs.iter().any(|tab| occurrence_key(tab) == key)
        {
            secondary.active = Some(key.into());
            return;
        }
        for pane in self.terminal_sidebar.layout.floating.values_mut() {
            if pane.tabs.iter().any(|tab| occurrence_key(tab) == key) {
                pane.active = Some(key.into());
                return;
            }
        }
    }

    fn close_terminal_tab(&mut self, key: &str) {
        if let Some(terminal_id) = self.terminal_id_for_key(key) {
            self.terminal_manager.close(&terminal_id);
        }
        self.terminal_sidebar.close(key);
    }

    fn active_terminal(&self) -> Option<(String, TerminalSnapshot)> {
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
        let id = self.terminal_id_for_key(&key)?;
        let terminal = self.terminal_manager.get(&id)?;
        Some((key, terminal.snapshot()))
    }

    fn terminal_view_state(snapshot: &TerminalSnapshot) -> TerminalViewState {
        let running = snapshot.state == ProcessState::Running;
        TerminalViewState {
            phase: TerminalPhase::Connected,
            process_state: Some(match snapshot.state {
                ProcessState::Running => TerminalProcessState::Running,
                ProcessState::Exited => TerminalProcessState::Exited,
                ProcessState::Failed => TerminalProcessState::Failed,
            }),
            exit_code: snapshot.exit_code,
            title: Some(snapshot.title.clone()),
            writable: running,
            error: snapshot.error.clone(),
            issue: None,
            agent_controlled: false,
            sandbox_mode: None,
            screen_text: snapshot.screen.clone(),
            render_revision: snapshot.revision,
            acknowledged_revision: snapshot.revision,
            cols: snapshot.cols,
            rows: snapshot.rows,
            max_cols: terminal::MAX_COLS,
            max_rows: terminal::MAX_ROWS,
        }
    }

    fn write_terminal_input(&mut self, data: &str, typed: bool, cx: &mut Context<Self>) {
        let Some((_, snapshot)) = self.active_terminal() else {
            return;
        };
        if let Some(terminal) = self.terminal_manager.get(&snapshot.id)
            && let Err(error) = terminal.write(data, typed)
        {
            self.terminal_error = Some(error);
        }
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

    fn start_terminal_pump(&mut self, cx: &mut Context<Self>) {
        if self.terminal_pump_started {
            return;
        }
        self.terminal_pump_started = true;
        cx.spawn(async move |view, cx| {
            loop {
                Timer::after(Duration::from_millis(50)).await;
                let updated = view.update(cx, |this, cx| {
                    let events = this.terminal_manager.drain_events();
                    let dirty = events.iter().any(|event| {
                        let (terminal::TerminalEvent::Output(id)
                        | terminal::TerminalEvent::State(id)) = event;
                        this.terminal_manager.get(id).is_some()
                    });
                    if dirty {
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
        &self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let title = terminal_copy(cx, "title", &[]);
        let new_label = terminal_copy(cx, "new", &[]);
        let snapshots = self.terminal_manager.list();
        let active = self.active_terminal();
        let body_height = (height - 118.0).max(80.0);
        if let Some((cols, rows)) = fit_grid(
            width - 18.0,
            body_height,
            7.8,
            18.0,
            terminal::MAX_COLS,
            terminal::MAX_ROWS,
        ) {
            for snapshot in &snapshots {
                if snapshot.state == ProcessState::Running
                    && (snapshot.cols != cols || snapshot.rows != rows)
                    && let Some(terminal) = self.terminal_manager.get(&snapshot.id)
                {
                    let _ = terminal.resize(cols, rows);
                }
            }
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
            let terminal_title = tab
                .content_key
                .as_deref()
                .and_then(|id| self.terminal_manager.get(id))
                .map(|terminal| terminal.snapshot().title)
                .or(tab.title.clone())
                .unwrap_or_else(|| title.to_string());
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
        if let Some((_, snapshot)) = active {
            let state = Self::terminal_view_state(&snapshot);
            let status = terminal_status(&state);
            if let Some(status) = status {
                let code = snapshot
                    .exit_code
                    .map_or_else(|| "—".into(), |code| code.to_string());
                let text = if matches!(status, TerminalStatus::Exited(_)) {
                    terminal_copy(cx, status_locale_key(&status), &[("code", &code)])
                } else {
                    terminal_copy(cx, status_locale_key(&status), &[])
                };
                let mut row = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .min_h(px(28.0))
                    .px(px(10.0))
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(text);
                if matches!(status, TerminalStatus::Exited(_) | TerminalStatus::Closed) {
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
            let lines: Vec<String> = if snapshot.screen.is_empty() {
                vec![String::new()]
            } else {
                snapshot.screen.lines().map(str::to_owned).collect()
            };
            let focused = self.terminal_focus.is_focused(window);
            let screen_lines = div()
                .flex()
                .flex_col()
                .min_w_0()
                .children(lines.into_iter().map(|line| {
                    div()
                        .h(px(18.0))
                        .whitespace_nowrap()
                        .child(if line.is_empty() {
                            SharedString::from(" ")
                        } else {
                            SharedString::from(line)
                        })
                }));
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
                    .font_family(SharedString::from(
                        self.terminal_manager.font_family().to_owned(),
                    ))
                    .text_size(px(self.terminal_manager.font_size() as f32))
                    .line_height(px((self.terminal_manager.font_size() as f32) * 1.4))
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
                            && snapshot.state == ProcessState::Running
                            && !snapshot.cursor_hidden,
                        |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .left(px(8.0 + f32::from(snapshot.cursor_col) * 7.8))
                                    .top(px(8.0 + f32::from(snapshot.cursor_row) * 18.0))
                                    .w(px(8.0))
                                    .h(px(17.0))
                                    .rounded(px(1.0))
                                    .bg(p.alias_state_business_primary)
                                    .opacity(0.75),
                            )
                        },
                    )
                    .child(scroll_area(
                        "terminal-scroll",
                        &self.terminal_scroll,
                        Elevation::L1,
                        screen_lines,
                        cx,
                    )),
            );
            if let Some(error) = snapshot.error.or(self.terminal_error.clone()) {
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
        vec![
            SettingsSectionRow {
                id: "account".into(),
                order: -10,
                label: account_copy(locale, "nav").unwrap_or("Account").into(),
            },
            SettingsSectionRow {
                id: "general".into(),
                order: 0,
                label: settings_shell::copy(locale, "general.nav").into(),
            },
            SettingsSectionRow {
                id: "models".into(),
                order: 10,
                label: models.text("nav"),
            },
            SettingsSectionRow {
                id: "agent-presets".into(),
                order: 20,
                label: AgentPresetCopy::new(locale).t("nav").to_string(),
            },
            SettingsSectionRow {
                id: "plugins".into(),
                order: 30,
                label: plugin_copy(language, "settingsEntry", &[]),
            },
        ]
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

    fn font_shortcut_blocked(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.terminal_focus.is_focused(window)
            || self.composer.read(cx).focus_handle(cx).is_focused(window)
            || self.theme_font_group.read(cx).contains_focus(window, cx)
    }

    fn adjust_font_shortcut(&mut self, delta: i32, cx: &mut Context<Self>) {
        if !self.namespace_writable("ui-theme") {
            return;
        }
        self.theme_runtime.adjust_font_sizes(delta);
        cx.notify();
    }

    fn increase_font_size(
        &mut self,
        _: &IncreaseFontSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.font_shortcut_blocked(window, cx) {
            self.adjust_font_shortcut(1, cx);
        }
    }

    fn decrease_font_size(
        &mut self,
        _: &DecreaseFontSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.font_shortcut_blocked(window, cx) {
            self.adjust_font_shortcut(-1, cx);
        }
    }

    fn select_general_setting(&mut self, id: &str, value: &str, cx: &mut Context<Self>) {
        self.selector_open = None;
        match id {
            "language" => {
                if let Some(locale) = Locale::ALL
                    .iter()
                    .copied()
                    .find(|locale| locale.code() == value)
                {
                    cx.update_global::<Catalog, _>(|catalog, _| catalog.set_locale(locale));
                    self.persist_setting("locale", "preference", json!(value));
                }
            }
            "transcript" => {
                self.transcript_view_mode = value.to_owned();
                self.persist_setting("ui-chat", "transcriptView", json!(value));
            }
            "collapse" => {
                self.collapse_timing = value.to_owned();
                self.persist_setting("ui-chat", "collapseTiming", json!(value));
            }
            "folded" => {
                self.folded_replies = value.to_owned();
                self.persist_setting("ui-chat", "foldedReplies", json!(value));
            }
            "performance" => {
                self.performance_usage = value.to_owned();
                self.persist_setting("ui-chat", "performanceUsage", json!(value));
            }
            "link-opening" => {
                self.link_opening = value.to_owned();
                self.persist_setting("ui-chat", "linkOpening", json!(value));
            }
            "busy-enter" => {
                self.busy_enter = value.to_owned();
                self.persist_setting("ui-conversation", "busyEnter", json!(value));
            }
            _ => {}
        }
        cx.notify();
    }

    fn selector_control(
        &self,
        id: &'static str,
        selected: &str,
        options: Vec<(&'static str, SharedString)>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = cx.theme().palette;
        let open = self.selector_open == Some(id) && !disabled;
        let selected_label = options
            .iter()
            .find(|(value, _)| *value == selected)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| SharedString::from(selected.to_owned()));
        let mut root = div().relative().child(
            div()
                .id(ElementId::Name(format!("settings-{id}").into()))
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(34.0))
                .px(px(12.0))
                .rounded(px(radius::MD))
                .bg(p.alias_bg_module_platform)
                .when(disabled, |style| style.opacity(0.45))
                .when(!disabled, |style| {
                    style
                        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                        .cursor_pointer()
                })
                .text_size(px(13.0))
                .text_color(p.alias_label_primary)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !disabled {
                        this.selector_open = if this.selector_open == Some(id) {
                            None
                        } else {
                            Some(id)
                        };
                        cx.notify();
                    }
                }))
                .child(selected_label)
                .child(
                    icon("chevron-down-outline")
                        .size(12.0)
                        .color(p.alias_label_secondary),
                ),
        );
        if open {
            let menu = div()
                .absolute()
                .top(px(38.0))
                .right(px(0.0))
                .min_w(px(180.0))
                .py(px(4.0))
                .rounded(px(10.0))
                .border(px(1.0))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_overlay)
                .shadow_md()
                .children(options.into_iter().map(|(value, label)| {
                    let selected = value == selected;
                    div()
                        .id(ElementId::Name(format!("settings-{id}-{value}").into()))
                        .flex()
                        .items_center()
                        .justify_between()
                        .h(px(32.0))
                        .px(px(12.0))
                        .cursor_pointer()
                        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                        .text_size(px(13.0))
                        .text_color(p.alias_label_primary)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_general_setting(id, value, cx);
                        }))
                        .child(label)
                        .when(selected, |style| {
                            style.child(
                                icon("check-outline")
                                    .size(12.0)
                                    .color(p.alias_brand_primary),
                            )
                        })
                }));
            root = root.child(menu);
        }
        root.into_any_element()
    }

    fn begin_action_cards_write(&mut self, cx: &mut Context<Self>) {
        if self.action_cards_busy
            || self.settings_busy("action-cards")
            || !self.namespace_served("action-cards")
            || !self.namespace_writable("action-cards")
        {
            return;
        }
        self.action_cards_failed = false;
        self.action_cards_busy = true;
        self.action_cards_write_generation += 1;
        let generation = self.action_cards_write_generation;
        let requested = !self.action_cards_enabled;
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        self.persist_setting_with_completion(
            "action-cards",
            "enabled",
            json!(requested),
            Some(reply_tx),
        );
        cx.spawn(async move |this, cx| {
            let accepted = reply_rx.await.unwrap_or(false);
            let _ = this.update(cx, |this, cx| {
                if this.action_cards_write_generation == generation {
                    this.action_cards_busy = false;
                    this.action_cards_failed = !accepted;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn action_cards_row(&mut self, locale: Locale, cx: &mut Context<Self>) -> Div {
        let p = cx.theme().palette;
        let enabled = self.action_cards_enabled;
        let can_write = !self.action_cards_busy
            && !self.settings_busy("action-cards")
            && self.namespace_served("action-cards")
            && self.namespace_writable("action-cards");
        let details_open = self.action_cards_details_open;
        let failed = self.action_cards_failed;
        let control = self.settings_toggle(
            "settings-action-cards",
            enabled,
            !can_write,
            move |this, cx| this.begin_action_cards_write(cx),
            cx,
        );
        let mut description = div()
            .relative()
            .mt(px(4.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(p.alias_label_secondary)
            .child(
                div()
                    .min_w_0()
                    .child(action_cards_copy(locale, "settings.description")),
            )
            .child(
                div()
                    .id("action-cards-details")
                    .cursor_pointer()
                    .size(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("info-outline").size(11.0))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.action_cards_details_open = !this.action_cards_details_open;
                        cx.notify();
                    })),
            );
        if details_open {
            description = description.child(
                div()
                    .absolute()
                    .top(px(28.0))
                    .left(px(-140.0))
                    .max_w(px(300.0))
                    .px(px(7.0))
                    .py(px(3.0))
                    .rounded(px(radius::SM))
                    .bg(p.alias_tooltip_bg)
                    .text_color(p.alias_tooltip_label)
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .child(action_cards_copy(locale, "settings.details")),
            );
        }
        let mut text = div()
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .text_color(p.alias_label_primary)
                    .child(action_cards_copy(locale, "settings.title")),
            )
            .child(description);
        if failed {
            text = text.child(
                div()
                    .mt(px(4.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_state_error_primary)
                    .child(action_cards_copy(locale, "settings.error")),
            );
        }
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(24.0))
            .py(px(16.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l2)
            .child(text)
            .child(control)
    }

    fn settings_toggle(
        &self,
        id: &'static str,
        enabled: bool,
        disabled: bool,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = cx.theme().palette;
        div()
            .id(id)
            .flex()
            .items_center()
            .w(px(36.0))
            .h(px(20.0))
            .p(px(2.0))
            .rounded(px(radius::PILL))
            .when(disabled, |style| style.opacity(0.45))
            .when(!disabled, |style| style.cursor_pointer())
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
                if !disabled {
                    on_click(this, cx);
                }
            }))
            .into_any_element()
    }

    fn general_settings_body(&mut self, cx: &mut Context<Self>) -> Div {
        let locale = cx.global::<Catalog>().locale();
        let language = locale.code();
        let p = cx.theme().palette;
        let mut col = div().flex().flex_col().w_full().relative();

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

        // order 0: language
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
        let language_options = Locale::ALL
            .iter()
            .map(|candidate| {
                let label = match candidate {
                    Locale::Zh => "中文",
                    Locale::En => "English",
                    Locale::Ja => "日本語",
                    Locale::Es => "Español",
                    Locale::Fr => "Français",
                    Locale::De => "Deutsch",
                    Locale::Ru => "Русский",
                    Locale::Pt => "Português",
                };
                (candidate.code(), SharedString::from(label))
            })
            .collect();
        col = col.child(self.settings_row(
            language_title,
            None,
            Some(self.selector_control(
                "language",
                locale.code(),
                language_options,
                !self.settings_writable || self.settings_busy("locale"),
                cx,
            )),
            cx,
        ));

        // order -20: permission preset, only while its settings namespace is served.
        if self.namespace_served("permission") {
            col = col.child(self.permission_picker.clone());
            if self.permission_directory.failure().is_some() {
                col = col.child(
                    div()
                        .py(px(4.0))
                        .text_size(px(12.0))
                        .text_color(p.alias_state_error_primary)
                        .child(cx.t(ns::COMMON, "load.failed")),
                );
            }
        }

        // order 10/11: native appearance cubes plus the disclosure-driven font group.
        col = col.child(self.theme_appearance_row.clone());
        col = col.child(self.theme_font_group.clone());

        // order 12: chat transcript presentation selectors.
        let chat_writable = self.namespace_served("ui-chat")
            && self.namespace_writable("ui-chat")
            && !self.settings_busy("ui-chat");
        if self.namespace_served("ui-chat") {
            let transcript_options = [
                ("compact", "settings.transcript.compact"),
                ("standard", "settings.transcript.standard"),
                ("detailed", "settings.transcript.detailed"),
                ("verbose", "settings.transcript.verbose"),
            ]
            .into_iter()
            .map(|(value, key)| (value, SharedString::from(chat_copy(locale, key))))
            .collect();
            col = col.child(self.settings_row(
                chat_copy(locale, "settings.transcript.title"),
                Some(chat_copy(locale, "settings.transcript.description").into()),
                Some(self.selector_control(
                    "transcript",
                    &self.transcript_view_mode,
                    transcript_options,
                    !chat_writable,
                    cx,
                )),
                cx,
            ));
            let collapse_options = [
                ("completion", "settings.collapse.completion"),
                ("next-input", "settings.collapse.nextInput"),
            ]
            .into_iter()
            .map(|(value, key)| (value, SharedString::from(chat_copy(locale, key))))
            .collect();
            col = col.child(self.settings_row(
                chat_copy(locale, "settings.collapse.title"),
                Some(chat_copy(locale, "settings.collapse.description").into()),
                Some(self.selector_control(
                    "collapse",
                    &self.collapse_timing,
                    collapse_options,
                    !chat_writable,
                    cx,
                )),
                cx,
            ));
            if self.transcript_view_mode != "verbose" {
                let folded_options = [
                    ("all", "settings.foldedReplies.all"),
                    ("final", "settings.foldedReplies.final"),
                ]
                .into_iter()
                .map(|(value, key)| (value, SharedString::from(chat_copy(locale, key))))
                .collect();
                col = col.child(self.settings_row(
                    chat_copy(locale, "settings.foldedReplies.title"),
                    Some(chat_copy(locale, "settings.foldedReplies.description").into()),
                    Some(self.selector_control(
                        "folded",
                        &self.folded_replies,
                        folded_options,
                        !chat_writable,
                        cx,
                    )),
                    cx,
                ));
            }
        }

        // order 15: developer tools.
        if self.namespace_served("ui-settings") {
            let enabled = self.developer_tools;
            let disabled =
                !self.namespace_writable("ui-settings") || self.settings_busy("ui-settings");
            col = col.child(self.settings_row(
                settings_shell::copy(locale, "developerTools.title"),
                Some(settings_shell::copy(locale, "developerTools.description").into()),
                Some(self.settings_toggle(
                    "settings-developer-tools",
                    enabled,
                    disabled,
                    move |this, cx| {
                        this.persist_setting("ui-settings", "enabled", json!(!enabled));
                        cx.notify();
                    },
                    cx,
                )),
                cx,
            ));
            if self.developer_tools_failed {
                col = col.child(
                    div()
                        .py(px(4.0))
                        .text_size(px(12.0))
                        .text_color(p.alias_state_error_primary)
                        .child(cx.t(ns::COMMON, "load.failed")),
                );
            }
        }

        // order 17: link opening. The native shell always has a browser-capable host bridge.
        if self.namespace_served("ui-chat") {
            let link_options = [
                ("sidebar", "settings.links.sidebar"),
                ("new-tab", "settings.links.newTab"),
            ]
            .into_iter()
            .map(|(value, key)| (value, SharedString::from(chat_copy(locale, key))))
            .collect();
            col = col.child(self.settings_row(
                chat_copy(locale, "settings.links.title"),
                Some(chat_copy(locale, "settings.links.description").into()),
                Some(self.selector_control(
                    "link-opening",
                    &self.link_opening,
                    link_options,
                    !chat_writable,
                    cx,
                )),
                cx,
            ));
        }

        // order 20: busy Enter delivery.
        if self.namespace_served("ui-conversation") {
            let enter_options = [
                ("queue", "settings.enter.queue"),
                ("steer", "settings.enter.steer"),
            ]
            .into_iter()
            .map(|(value, key)| {
                (
                    value,
                    SharedString::from(dsh_client_ui_conversation::units::u117a::l10n::t(
                        language,
                        key,
                        &[],
                    )),
                )
            })
            .collect();
            col = col.child(
                self.settings_row(
                    dsh_client_ui_conversation::units::u117a::l10n::t(
                        language,
                        "settings.enter.title",
                        &[],
                    ),
                    Some(
                        dsh_client_ui_conversation::units::u117a::l10n::t(
                            language,
                            "settings.enter.description",
                            &[],
                        )
                        .into(),
                    ),
                    Some(self.selector_control(
                        "busy-enter",
                        &self.busy_enter,
                        enter_options,
                        !self.namespace_writable("ui-conversation")
                            || self.settings_busy("ui-conversation"),
                        cx,
                    )),
                    cx,
                ),
            );
        }

        // order 30: performance and usage.
        if self.namespace_served("ui-chat") {
            let performance_options = [
                ("compact", "settings.performance.compact"),
                ("detailed", "settings.performance.detailed"),
            ]
            .into_iter()
            .map(|(value, key)| (value, SharedString::from(chat_copy(locale, key))))
            .collect();
            col = col.child(self.settings_row(
                chat_copy(locale, "settings.performance.title"),
                Some(chat_copy(locale, "settings.performance.description").into()),
                Some(self.selector_control(
                    "performance",
                    &self.performance_usage,
                    performance_options,
                    !chat_writable,
                    cx,
                )),
                cx,
            ));
        }

        // order 40: action cards, registered only while its owning namespace is served.
        if self.namespace_served("action-cards") {
            col = col.child(self.action_cards_row(locale, cx));
        }

        // order 90: session-log upload, registered only while served.
        col = col.child(self.session_log_preference.clone());

        // order 100: current version.
        col.child(
            self.settings_row(
                settings_shell::copy(locale, "version.label"),
                None,
                Some(
                    div()
                        .text_size(px(13.0))
                        .text_color(p.alias_label_secondary)
                        .child(env!("CARGO_PKG_VERSION"))
                        .into_any_element(),
                ),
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
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match active.unwrap_or("general") {
            "general" => self.general_settings_body(cx).into_any_element(),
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
        div().flex().justify_center().w_full().child(card)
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
        let runtime_state = self.runtime.read(cx);
        let snapshot = runtime_state.snapshot();
        let runtime_error = runtime_state.error.clone();
        let workflow_nodes = self.central_engine.view_nodes("chat");
        let blank = snapshot.nodes.is_empty()
            && snapshot.streaming.is_none()
            && workflow_nodes.is_empty()
            && runtime_error.is_none();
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
            .nodes
            .iter()
            .find_map(|node| match node {
                ConversationNode::User { content, .. } => {
                    Some(SharedString::from(content_text(content)))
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
            let mut transcript_rows = Vec::new();
            let mut resident_bytes = 0usize;
            for row in rows(&snapshot, chat_language).into_iter().rev() {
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
            let transcript_list = gpui::list(self.transcript_list.clone(), move |index, _, cx| {
                let row = if index < chat_row_count {
                    render_row(&transcript_rows[index], cx)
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
                browser.replace_snapshot(snapshot, window, cx);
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
            }
            if self.right_sidebar.read(cx).controller.session_id != session_id.as_str() {
                self.right_sidebar.update(cx, |view, cx| {
                    view.controller.session_id = session_id.as_str().to_owned();
                    cx.notify();
                });
            }
        }
        self.sync_workspace_sessions(cx);
        if runtime_revision != self.runtime_revision {
            if let Err(error) = self.central_engine.replace_window(central_events) {
                eprintln!("dsh-gpui: conversation engine rejected window: {error}");
            }
            self.runtime_revision = runtime_revision;
        }
        self.sync_workflow_panels(window, cx);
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
            .on_action(cx.listener(Self::increase_font_size))
            .on_action(cx.listener(Self::decrease_font_size))
            .on_action(cx.listener(|_, _: &FocusNext, window, _| window.focus_next()))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, _| window.focus_prev()))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if InputModality::set(cx, InputModality::Keyboard) {
                    cx.notify();
                }
                let modifiers = event.keystroke.modifiers;
                let primary = if cfg!(target_os = "macos") {
                    modifiers.platform
                } else {
                    modifiers.control
                };
                let secondary_only = primary
                    && !modifiers.alt
                    && !modifiers.function
                    && if cfg!(target_os = "macos") {
                        !modifiers.control
                    } else {
                        !modifiers.platform
                    };
                let delta = match event.keystroke.key.as_str() {
                    "=" | "equal" | "+" | "plus" if secondary_only => 1,
                    "-" | "minus" if secondary_only && !modifiers.shift => -1,
                    _ => 0,
                };
                if delta != 0 && !event.is_held && !this.font_shortcut_blocked(window, cx) {
                    cx.stop_propagation();
                    this.adjust_font_shortcut(delta, cx);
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
        root = root.child(self.open_toast.clone());
        root = root.child(self.session_log_toast.clone());
        if self.settings_state.open {
            let rows = self.settings_rows(cx);
            let active = self
                .settings_state
                .resolved_active(&rows)
                .map(str::to_owned);
            let body = self.settings_section_body(active.as_deref(), cx);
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
        let system = Appearance::from_window(cx.window_appearance());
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
                                        let remotes = remote::native_session_remotes(ready.url, ready.authentication_cookie);
                                        let sessions = ClientSessions::new(remotes);
                                        let cwd = std::env::current_dir().ok().map(|p| p.display().to_string());
                                        let id = sessions.create(api::SessionCreateRequest {
                                            workspace_id: None,
                                            cwd,
                                            session_id: None,
                                            agent_preset: None,
                                        }).await.map_err(|e| e.to_string())?;
                                        Ok::<_, String>((sessions, id))
                                    }.await;
                                    let _ = tx.send(result);
                                });
                            }
                        }
                        created = created_rx.recv() => {
                            let Some(result) = created else { break };
                            match result {
                                Ok((sessions, id)) => {
                                    let _ = cx.update(|cx| {
                                        install_session_runtime(runtime.clone(), sessions, id, cx)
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
