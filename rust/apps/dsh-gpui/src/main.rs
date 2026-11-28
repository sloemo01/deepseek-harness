//! Native GPUI shell for DeepSeek Harness: AppFrame columns, sidebar, conversation and composer.

mod launch;
mod workspace_files;

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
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
use dsh_client_ui_reference::units::u147c::{Kind as ReferenceKind, format_mention, next_mention};
use dsh_client_ui_sidebar_documentpreview::units::u164a::{
    DocumentFileBytes, DocumentLoadMode, DocumentPreview, DocumentPreviewDefinition,
    DocumentPreviewEvent, DocumentPreviewSnapshot, ExcelLimits, RemoteFailure, TextPage,
    TextTabState, ZoomPreference, builtin_document_previews, derive_document_data,
    document_content, matching_document_previews,
};
use dsh_client_ui_sidebar_files::units::u162a::{
    EntryKind as FileEntryKind, FilesController, FilesNavigatorView, WorkspaceEntry,
};
use dsh_ui_prelude::components::{icon_button, scroll_area, truncated};
use dsh_ui_prelude::gpui::{
    self, App, Application, ClipboardItem, Context, ElementId, Entity, ExternalPaths, FocusHandle,
    FontWeight, KeyBinding, KeyDownEvent, MouseButton, ScrollHandle, SharedString, Subscription,
    Window, actions, div, linear_color_stop, linear_gradient, prelude::*, px, relative,
};
use dsh_ui_prelude::layout::{self, SidebarPresentation};
use dsh_ui_prelude::locale::ns;
use dsh_ui_prelude::metrics::{composer as cm, conversation as conv, radius, sidebar as sb};
use dsh_ui_prelude::theme::TextToken;
use dsh_ui_prelude::window::{
    leading_chrome_clearance, main_window_options, windows_caption_controls,
};
use dsh_ui_prelude::{
    ActiveTheme, Appearance, Catalog, DshAssets, Elevation, FishLogo, FocusRing, InputModality,
    Locale, Localize, Platform, Theme, WindowDragRegion, icon,
};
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
        Quit
    ]
);

struct Message {
    from_user: bool,
    body: SharedString,
}

struct FileOperationState {
    kind: FileOperationKind,
    target: String,
    draft: String,
}

struct HarnessShell {
    sidebar_open: bool,
    sidebar_width: f32,
    last_viewport: f32,
    composer_focus: FocusHandle,
    toggle_focus: FocusHandle,
    new_session_focus: FocusHandle,
    draft: String,
    messages: Vec<Message>,
    transcript_scroll: ScrollHandle,
    sidebar_scroll: ScrollHandle,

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
        runtime_handle: tokio::runtime::Handle,
    ) -> Self {
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            let system = Appearance::from_window(window.appearance());
            cx.update_global::<Theme, _>(|theme, _| theme.set_system_appearance(system));
            cx.notify();
        });
        let composer_focus = cx.focus_handle().tab_index(3).tab_stop(true);
        window.focus(&composer_focus);

        let (workspace, workspace_error) = match WorkspaceBackend::current() {
            Ok(workspace) => (Some(workspace), None),
            Err(error) => (None, Some(error)),
        };
        let files_navigator =
            cx.new(|cx| FilesNavigatorView::new(FilesController::new(Vec::new()), cx));
        let locale = cx
            .try_global::<Catalog>()
            .map_or(Locale::En, |catalog| catalog.locale());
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

        let mut subscriptions = vec![appearance];
        subscriptions.push(cx.observe(&files_navigator, |this, navigator, cx| {
            this.navigator_changed(navigator, cx);
        }));
        subscriptions.push(cx.subscribe(&document_preview, |this, _, event, cx| {
            this.document_event(event, cx);
        }));

        let mut this = Self {
            sidebar_open: f32::from(window.viewport_size().width) >= layout::SIDEBAR_AUTO_COLLAPSE,
            sidebar_width: layout::SIDEBAR_DEFAULT,
            last_viewport: f32::from(window.viewport_size().width),
            composer_focus,
            toggle_focus: cx.focus_handle().tab_index(1).tab_stop(true),
            new_session_focus: cx.focus_handle().tab_index(2).tab_stop(true),
            draft: String::new(),
            messages: Vec::new(),
            transcript_scroll: ScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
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
            operation_focus: cx.focus_handle().tab_index(4).tab_stop(true),
            open_apps: Vec::new(),
            open_path_cell,
            open_execute: execute.clone(),
            open_report: report.clone(),
            runtime_handle,
            _subscriptions: subscriptions,
        };
        this.refresh_workspace(cx);
        this.load_open_apps(cx);
        this.start_workspace_polling(cx);
        this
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
                            tab.pages.insert(1, TextPage { text, lines });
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
                || dsh_client_ui_sidebar_documentpreview::units::u164a::DocumentData::None,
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
                    Some(dsh_client_ui_sidebar_documentpreview::units::u164a::DocumentContent::Text { text, .. }) => text,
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
                        for path in paths {
                            if let Some(mention) = format_mention(&path, ReferenceKind::File, true)
                            {
                                if !this.draft.is_empty() && !this.draft.ends_with([' ', '\n']) {
                                    this.draft.push(' ');
                                }
                                this.draft.push_str(&mention);
                            }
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
        cx.notify();
    }

    fn close_drawer(&mut self, _: &CloseDrawer, window: &mut Window, cx: &mut Context<Self>) {
        if SidebarPresentation::for_viewport(f32::from(window.viewport_size().width))
            == SidebarPresentation::Drawer
        {
            self.sidebar_open = false;
            cx.notify();
        }
    }

    fn new_session(&mut self, _: &NewSession, window: &mut Window, cx: &mut Context<Self>) {
        self.messages.clear();
        self.draft.clear();
        window.focus(&self.composer_focus);
        cx.notify();
    }

    fn send(&mut self, _: &SendMessage, _: &mut Window, cx: &mut Context<Self>) {
        let body = self.draft.trim().to_string();
        if body.is_empty() {
            return;
        }
        self.messages.push(Message {
            from_user: true,
            body: body.into(),
        });
        self.draft.clear();
        self.transcript_scroll.scroll_to_bottom();
        cx.notify();
    }

    fn composer_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if ks.modifiers.platform || ks.modifiers.control {
            return;
        }
        match ks.key.as_str() {
            "enter" if ks.modifiers.shift => self.draft.push('\n'),
            "enter" => return self.send(&SendMessage, window, cx),
            "backspace" => {
                self.draft.pop();
            }
            "tab" | "escape" => return,
            _ => match &ks.key_char {
                Some(ch) => self.draft.push_str(ch),
                None => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn text(token: TextToken) -> gpui::Div {
        div()
            .text_size(px(token.size))
            .line_height(px(token.line_height))
            .font_weight(token.weight)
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
                .child(scroll_area(
                    "sidebar-scroll",
                    &self.sidebar_scroll,
                    Elevation::L2,
                    div().flex().flex_col().px(px(sb::PAINT_INSET)).child(
                        div()
                            .px(px(sb::ROW_PADDING - sb::PAINT_INSET))
                            .pt(px(12.0))
                            .text_size(px(12.0))
                            .line_height(px(20.0))
                            .text_color(p.alias_label_tertiary)
                            .child(truncated(navigation)),
                    ),
                    cx,
                ))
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
        };
        root.child(content)
    }

    fn composer(
        &self,
        hero: bool,
        column: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let token = theme.typography.composer();
        let family = theme.typography.text_family.clone();
        let shadow = theme.elevation_soft(p.alias_border_l2);
        let focused = self.composer_focus.is_focused(window);
        let placeholder = cx.t(
            ns::CONVERSATION,
            if hero {
                "placeholder.hero"
            } else {
                "placeholder.default"
            },
        );
        let empty = self.draft.is_empty();
        let caret = || {
            div()
                .flex_none()
                .w(px(1.5))
                .h(px(token.size + 4.0))
                .bg(p.alias_state_business_primary)
        };
        let lines: Vec<_> = self
            .draft
            .split('\n')
            .map(|l| SharedString::from(l.to_string()))
            .collect();
        let last = lines.len().saturating_sub(1);
        let text = div()
            .flex()
            .flex_col()
            .text_color(p.alias_label_primary)
            .children(lines.into_iter().enumerate().map(|(i, line)| {
                div()
                    .flex()
                    .items_center()
                    .min_h(px(token.line_height))
                    .child(line)
                    .when(focused && i == last, |row| row.child(caret()))
            }));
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
            .child(text)
            .when(empty, |el| {
                el.child(
                    truncated(placeholder)
                        .absolute()
                        .top(px(cm::INPUT_PADDING.0))
                        .left(px(cm::INPUT_PADDING.3 + if focused { 2.0 } else { 0.0 }))
                        .right(px(cm::INPUT_PADDING.1))
                        .text_color(p.alias_label_caption),
                )
            });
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
            .track_focus(&self.composer_focus)
            .on_key_down(cx.listener(Self::composer_key))
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.border_color(p.alias_state_business_primary)
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.import_external_paths(paths.paths(), cx)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.composer_focus);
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
        let blank = self.messages.is_empty();
        let clearance = if self.sidebar_open {
            0.0
        } else {
            leading_chrome_clearance(platform, window.is_fullscreen())
        };
        let title: SharedString = self
            .messages
            .first()
            .map(|m| m.body.clone())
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
            .when(platform.has_custom_titlebar(), |h| {
                h.child(div().flex_1()).child(windows_caption_controls(cx))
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
            let base = typography.markdown_base();
            let transcript = div()
                .flex()
                .flex_col()
                .items_center()
                .w_full()
                .py(px(16.0))
                .gap(px(16.0))
                .children(self.messages.iter().map(|m| {
                    let row = div().flex().w(px(width)).max_w(relative(1.0));
                    let mut text = Self::text(base)
                        .text_color(p.alias_label_primary)
                        .child(m.body.clone());
                    let mentions = Self::file_mentions(m.body.as_ref());
                    if !mentions.is_empty() {
                        text = text.child(
                            div().flex().flex_wrap().gap(px(5.0)).pt(px(4.0)).children(
                                mentions
                                    .into_iter()
                                    .enumerate()
                                    .map(|(index, (path, label))| {
                                        let open_path = path.clone();
                                        div()
                                            .id(ElementId::named_usize(
                                                "workspace-file-reference",
                                                index,
                                            ))
                                            .flex_none()
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(radius::PILL))
                                            .bg(p.specific_selector)
                                            .text_size(px(11.0))
                                            .line_height(px(16.0))
                                            .text_color(p.alias_label_primary_bluish)
                                            .cursor_pointer()
                                            .child(label)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_reference(&open_path, cx)
                                            }))
                                    }),
                            ),
                        );
                    }
                    if m.from_user {
                        row.justify_end().child(
                            text.max_w(relative(0.8))
                                .px(px(12.0))
                                .py(px(8.0))
                                .rounded(px(radius::MD))
                                .bg(p.specific_bubble),
                        )
                    } else {
                        row.child(text)
                    }
                }));
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(scroll_area(
                    "transcript",
                    &self.transcript_scroll,
                    Elevation::L1,
                    transcript,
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
        let rightbar = if self.files_open {
            (viewport * layout::RIGHTBAR_DEFAULT_RATIO).max(layout::RIGHTBAR_MIN)
        } else {
            0.0
        };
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
            .on_action(cx.listener(Self::toggle_files))
            .on_action(cx.listener(Self::new_session))
            .on_action(cx.listener(Self::close_drawer))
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
        if columns.rightbar > 0.0 {
            root = root.child(self.workspace_panel(columns.rightbar, window, cx));
        }
        root = root.child(self.open_toast.clone());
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

fn open_main_window(launch: &launch::Launch, cx: &mut App) {
    let platform = Platform::current();
    let title = cx.t(ns::COMMON, "brand.localBuild");
    let options = main_window_options(cx, platform, title);
    cx.open_window(options, |window, cx| {
        cx.new(|cx| HarnessShell::new(window, cx, launch.runtime_handle()))
    })
    .expect("open main window");
    apply_sidebar_vibrancy_material();
}

/// Focus or recreate the primary window, never during quit.
fn focus_primary_window(launch: &launch::Launch, cx: &mut App) {
    if launch.is_quitting() {
        return;
    }
    match cx.windows().first().copied() {
        Some(window) => {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        None => open_main_window(launch, cx),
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
    let application = Application::new().with_assets(DshAssets::new());
    {
        let launch = launch.clone();
        application.on_open_urls(move |urls| launch.open_urls(urls));
    }
    {
        let launch = launch.clone();
        application.on_reopen(move |cx| {
            if cx.windows().is_empty() {
                focus_primary_window(&launch, cx);
            }
        });
    }
    application.run(move |cx: &mut App| {
        let system = Appearance::from_window(cx.window_appearance());
        dsh_ui_prelude::init(cx, system, Locale::detect());
        cx.bind_keys([
            KeyBinding::new("secondary-b", ToggleSidebar, None),
            KeyBinding::new("secondary-shift-f", ToggleFiles, None),
            KeyBinding::new("secondary-n", NewSession, None),
            KeyBinding::new("tab", FocusNext, None),
            KeyBinding::new("shift-tab", FocusPrevious, None),
            KeyBinding::new("escape", CloseDrawer, None),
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
            cx.spawn(async move |cx| {
                while activations.recv().await.is_some() {
                    let launch = launch.clone();
                    if cx.update(|cx| focus_primary_window(&launch, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        if let Some(mut states) = backend_states {
            cx.spawn(async move |_| {
                while let Some(state) = states.recv().await {
                    eprintln!("dsh-gpui: backend {state:?}");
                }
            })
            .detach();
        }
        launch.start_backend();
        open_main_window(&launch, cx);
        cx.activate(true);
    });
}
