//! Native GPUI presentation for the sidebar import action and dialog.

use std::path::PathBuf;
use std::time::Duration;

use dsh_ui_prelude::{
    ActiveTheme, FluentBuilder, FocusRing, Palette, div,
    gpui::{
        self, AnyElement, App, AppContext, Context, EventEmitter, FocusHandle, InteractiveElement,
        IntoElement, KeyDownEvent, ParentElement, PathPromptOptions, Render, SharedString,
        StatefulInteractiveElement, Styled, Timer, Window, relative,
    },
    icon,
    metrics::radius,
    px,
};

use super::locales::{ImportCopy, file_size_text};
use super::model::{
    DialogState, ImportDialogModel, ImportFile, ImportFileData, ImportWorkspace, ProgressValue,
    progress_value, running_text, summary_lines,
};

/// User-visible command emitted by the native importer surface. Integration
/// owns the asynchronous import operation; the view retains exact local UI state.
#[derive(Clone, Debug, PartialEq)]
pub enum ImportUiAction {
    OpenDialog,
    CloseDialog,
    ChooseFile,
    Submit {
        file: ImportFile,
        workspace: ImportWorkspace,
    },
    PickWorkspace {
        workspace_id: String,
    },
    PickerOpen(bool),
}

impl EventEmitter<ImportUiAction> for ImportSessionsActionView {}
impl EventEmitter<ImportUiAction> for ImportDialogView {}

struct ImportTooltip(SharedString);

impl Render for ImportTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        div()
            .rounded(px(radius::SM))
            .max_w(px(360.0))
            .px(px(7.0))
            .py(px(3.0))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .bg(palette.alias_tooltip_bg)
            .text_color(palette.alias_tooltip_label)
            .child(self.0.clone())
    }
}

/// Sidebar action trigger. `allowed` is the Remote-access capability seat; an
/// integration that has already rendered the New-session row composes this
/// trigger after that row, exactly as the slot wrapper does.
pub struct ImportSessionsActionView {
    pub wide: bool,
    pub allowed: bool,
    pub dialog_open: bool,
    pub copy: ImportCopy,
    focus: FocusHandle,
    tooltip_visible: bool,
    tooltip_generation: u64,
}

impl ImportSessionsActionView {
    pub fn new(wide: bool, allowed: bool, language: &str, cx: &mut Context<Self>) -> Self {
        Self {
            wide,
            allowed,
            dialog_open: false,
            copy: ImportCopy::new(language),
            focus: cx.focus_handle().tab_stop(true),
            tooltip_visible: false,
            tooltip_generation: 0,
        }
    }

    pub fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog_open = false;
        cx.notify();
    }

    fn schedule_tooltip(&mut self, cx: &mut Context<Self>) {
        self.tooltip_generation = self.tooltip_generation.wrapping_add(1);
        let generation = self.tooltip_generation;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(500)).await;
            let _ = view.update(cx, |this, cx| {
                if this.tooltip_generation == generation {
                    this.tooltip_visible = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn hide_tooltip(&mut self, cx: &mut Context<Self>) {
        self.tooltip_generation = self.tooltip_generation.wrapping_add(1);
        self.tooltip_visible = false;
        cx.notify();
    }

    fn trigger_tooltip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let label: SharedString = self.copy.t("action.label").into();
        let tip = div()
            .id("deepseek-chat-import-trigger-tooltip")
            .absolute()
            .px(px(7.0))
            .py(px(3.0))
            .rounded(px(radius::SM))
            .bg(palette.alias_tooltip_bg)
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(palette.alias_tooltip_label)
            .whitespace_nowrap()
            .child(label);
        let tip = if self.wide {
            tip.top(relative(1.0)).left_1_2().mt(px(8.0))
        } else {
            tip.left(relative(1.0)).top(px(5.0)).ml(px(10.0))
        };
        gpui::deferred(tip)
    }

    /// Render only the trigger. When `allowed` is false the oracle returns the
    /// wrapped row unchanged, so this adapter intentionally paints nothing.
    fn render_trigger(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.allowed {
            return div().into_any_element();
        }
        let palette = cx.theme().palette;
        let wide = self.wide;
        let trigger = div()
            .id("deepseek-chat-import-trigger")
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(if wide { 38.0 } else { 36.0 }))
            .rounded(px(radius::MD))
            .border(px(0.5))
            .border_color(if wide {
                palette.alias_border_l3
            } else {
                gpui::rgba(0)
            })
            .bg(if wide {
                palette.alias_button_elevated_fill
            } else {
                gpui::rgba(0)
            })
            .text_color(palette.alias_label_primary)
            .cursor_pointer()
            .hover(move |style| {
                style.bg(if wide {
                    palette.alias_button_floating_hover
                } else {
                    palette.alias_interactive_bg_hover
                })
            })
            .track_focus(&self.focus)
            .focus_ring_inset(cx)
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if *over {
                    this.schedule_tooltip(cx);
                } else {
                    this.hide_tooltip(cx);
                }
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.hide_tooltip(cx);
                this.dialog_open = true;
                cx.emit(ImportUiAction::OpenDialog);
                cx.notify();
            }))
            .child(if wide {
                icon("upload-outline").medium().size(14.0)
            } else {
                icon("upload-outline").size(18.0)
            });
        div()
            .relative()
            .flex_none()
            .child(trigger)
            .when(self.tooltip_visible, |root| {
                root.child(self.trigger_tooltip(cx))
            })
            .into_any_element()
    }
}

impl Render for ImportSessionsActionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_trigger(cx)
    }
}

/// Native dialog state and renderer. The struct is deliberately platform-neutral
/// in its public mutations so tests and future browser/WASM adapters can drive
/// the same state machine without GPUI.
pub struct ImportDialogView {
    pub model: ImportDialogModel,
    pub workspaces: Vec<ImportWorkspace>,
    pub copy: ImportCopy,
    dialog_focus: FocusHandle,
    close_focus: FocusHandle,
    file_focus: FocusHandle,
    workspace_focus: FocusHandle,
    initial_focus_done: bool,
}

impl ImportDialogView {
    pub fn new(
        workspaces: Vec<ImportWorkspace>,
        current_session_id: Option<&str>,
        language: &str,
        cx: &mut Context<Self>,
    ) -> Self {
        let model = ImportDialogModel::new(&workspaces, current_session_id);
        Self {
            model,
            workspaces,
            copy: ImportCopy::new(language),
            dialog_focus: cx.focus_handle(),
            close_focus: cx.focus_handle().tab_stop(true),
            file_focus: cx.focus_handle().tab_stop(true),
            workspace_focus: cx.focus_handle().tab_stop(true),
            initial_focus_done: false,
        }
    }

    pub fn set_file(&mut self, file: ImportFile, cx: &mut Context<Self>) {
        self.model.choose_file(file);
        cx.notify();
    }

    pub fn set_progress(
        &mut self,
        progress: super::upload::UploadProgress,
        cx: &mut Context<Self>,
    ) {
        self.model.update_progress(progress);
        cx.notify();
    }

    pub fn selected_workspace(&self) -> Option<&ImportWorkspace> {
        self.workspaces
            .iter()
            .find(|workspace| Some(&workspace.workspace_id) == self.model.workspace_id.as_ref())
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.model.close();
        cx.emit(ImportUiAction::CloseDialog);
        cx.notify();
    }

    fn submit_target(&self) -> Option<(ImportFile, ImportWorkspace)> {
        if self.model.running() {
            return None;
        }
        let file = self.model.file.clone()?;
        let workspace = self.selected_workspace()?.clone();
        Some((file, workspace))
    }

    fn render_close_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        div()
            .id("deepseek-chat-import-close")
            .flex_none()
            .size(px(28.0))
            .rounded(px(radius::SM))
            .flex()
            .items_center()
            .justify_center()
            .text_color(palette.alias_label_secondary)
            .cursor_pointer()
            .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
            .track_focus(&self.close_focus)
            .focus_ring_inset(cx)
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
            .child(icon("close-outline").size(14.0))
    }

    fn render_outline_button(
        &self,
        id: &'static str,
        label: String,
        enabled: bool,
        small: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let palette = cx.theme().palette;
        let button = div()
            .id(id)
            .h(px(if small { 28.0 } else { 36.0 }))
            .px(px(if small { 10.0 } else { 14.0 }))
            .rounded(px(if small { radius::SM } else { radius::MD }))
            .border(px(0.5))
            .border_color(palette.alias_border_l3)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .text_size(px(if small { 12.0 } else { 14.0 }))
            .line_height(px(if small { 18.0 } else { 22.0 }))
            .text_color(palette.alias_label_primary);
        let button = if enabled {
            button
                .cursor_pointer()
                .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
                .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
        } else {
            button.opacity(0.4).cursor_not_allowed()
        };
        button.child(label)
    }

    fn render_primary_button(
        &self,
        id: &'static str,
        label: String,
        enabled: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let palette = cx.theme().palette;
        let button = div()
            .id(id)
            .h(px(36.0))
            .px(px(14.0))
            .rounded(px(radius::MD))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .text_size(px(14.0))
            .line_height(px(22.0))
            .bg(if enabled {
                palette.alias_button_primary_fill
            } else {
                palette.alias_button_primary_dimmed
            })
            .text_color(palette.alias_label_primary_foreground);
        let button = if enabled {
            button
                .cursor_pointer()
                .hover(move |style| style.bg(palette.alias_button_primary_hover))
                .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
        } else {
            button.opacity(0.4).cursor_not_allowed()
        };
        button.child(label)
    }

    fn render_file_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let running = self.model.running();
        let file = self.model.file.clone();
        let choose_label = if file.is_none() {
            self.copy.t("dialog.chooseFile").to_owned()
        } else {
            self.copy.t("dialog.changeFile").to_owned()
        };
        let choose_button = div()
            .id("deepseek-chat-import-choose-file")
            .h(px(28.0))
            .px(px(10.0))
            .rounded(px(radius::SM))
            .border(px(0.5))
            .border_color(palette.alias_border_l3)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(palette.alias_label_primary)
            .track_focus(&self.file_focus)
            .focus_ring_inset(cx);
        let choose_button = if running {
            choose_button.opacity(0.4).cursor_not_allowed()
        } else {
            choose_button
                .cursor_pointer()
                .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.emit(ImportUiAction::ChooseFile);
                }))
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_w_0()
            .when_some(file, |row, file| {
                row.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .text_color(palette.alias_label_primary)
                        .child(file.name.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(palette.alias_label_secondary)
                        .child(file_size_text(file.size)),
                )
            })
            .child(choose_button.child(choose_label))
    }

    fn render_workspace_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.model.picker_open {
            return None;
        }
        let palette = cx.theme().palette;
        let rows = self.workspaces.clone();
        let selected = self.model.workspace_id.clone();
        let menu = div()
            .id("deepseek-chat-import-workspace-menu")
            .absolute()
            .top(px(36.0))
            .left(px(0.0))
            .w(px(280.0))
            .max_h(px(244.0))
            .overflow_y_scroll()
            .rounded(px(radius::MD))
            .border(px(0.5))
            .border_color(palette.alias_border_l2)
            .bg(palette.alias_bg_layer_3)
            .shadow(cx.theme().elevation_panel(palette.alias_border_l1))
            .py(px(4.0))
            .children(rows.into_iter().enumerate().map(|(index, workspace)| {
                let id = workspace.workspace_id.clone();
                let is_selected = selected.as_ref() == Some(&workspace.workspace_id);
                div()
                    .id(("deepseek-chat-import-workspace", index))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .cursor_pointer()
                    .bg(if is_selected {
                        palette.alias_interactive_bg_hover
                    } else {
                        gpui::rgba(0)
                    })
                    .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.model.pick_workspace(id.clone());
                        cx.emit(ImportUiAction::PickWorkspace {
                            workspace_id: id.clone(),
                        });
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(palette.alias_label_primary)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(workspace.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(palette.alias_label_secondary)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(workspace.path.clone()),
                    )
            }))
            .into_any_element();
        Some(menu)
    }

    fn render_workspace_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let running = self.model.running();
        let workspace = self.selected_workspace().cloned();
        let title = workspace
            .as_ref()
            .map(|workspace| workspace.title.clone())
            .unwrap_or_else(|| self.copy.t("dialog.chooseWorkspace").to_owned());
        let path = workspace.as_ref().map(|workspace| workspace.path.clone());
        let button = div()
            .id("deepseek-chat-import-workspace-button")
            .h(px(32.0))
            .px(px(10.0))
            .min_w_0()
            .max_w_full()
            .rounded(px(radius::MD))
            .border(px(0.5))
            .border_color(palette.alias_border_l3)
            .bg(palette.alias_button_elevated_fill)
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(14.0))
            .line_height(px(22.0))
            .text_color(palette.alias_label_primary)
            .track_focus(&self.workspace_focus)
            .focus_ring_inset(cx);
        let button = if running {
            button.opacity(0.6).cursor_default()
        } else {
            button
                .cursor_pointer()
                .hover(move |style| style.bg(palette.alias_button_floating_hover))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.model.toggle_picker();
                    cx.emit(ImportUiAction::PickerOpen(this.model.picker_open));
                    cx.notify();
                }))
        };
        let button = button
            .child(icon("folder-close").size(16.0))
            .child(
                div()
                    .id("deepseek-chat-import-workspace-title")
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .when_some(path, |element, path| {
                        element.tooltip(move |_, cx| {
                            cx.new(|_| ImportTooltip(path.clone().into())).into()
                        })
                    })
                    .child(title),
            )
            .child(icon("chevron-down-outline").size(14.0));
        div()
            .relative()
            .min_w_0()
            .child(button)
            .when_some(self.render_workspace_menu(cx), |row, menu| row.child(menu))
    }

    fn render_progress(
        &self,
        progress: super::upload::UploadProgress,
        label: String,
        palette: Palette,
    ) -> AnyElement {
        match progress_value(progress) {
            ProgressValue::Determinate { value, max } => {
                let fraction = if max > 0.0 {
                    (value / max).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                self.render_progress_bar(Some(fraction as f32), label, palette)
            }
            ProgressValue::Indeterminate => self.render_progress_bar(None, label, palette),
        }
    }

    fn render_progress_bar(
        &self,
        fraction: Option<f32>,
        label: String,
        palette: Palette,
    ) -> AnyElement {
        let width = fraction.unwrap_or(0.4).clamp(0.0, 1.0);
        div()
            .id("deepseek-chat-import-progress")
            .h(px(6.0))
            .mt(px(16.0))
            .w_full()
            .rounded(px(3.0))
            .overflow_hidden()
            .bg(palette.alias_bg_layer_3)
            .tooltip(move |_, cx| cx.new(|_| ImportTooltip(label.clone().into())).into())
            .child(
                div()
                    .h_full()
                    .w(relative(width))
                    .rounded(px(3.0))
                    .bg(palette.alias_state_business_primary),
            )
            .into_any_element()
    }

    fn render_modal_chrome(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        body: AnyElement,
        footer: AnyElement,
        include_description: bool,
    ) -> impl IntoElement {
        let palette = cx.theme().palette;
        let card_shadow = cx.theme().elevation_prominent(palette.alias_border_l1);
        let viewport = window.viewport_size();
        let title = self.copy.t("dialog.title").to_owned();
        let description = self.copy.t("dialog.description").to_owned();
        let close = self.render_close_button(cx).into_any_element();
        let card = div()
            .id("deepseek-chat-import-dialog-card")
            .track_focus(&self.dialog_focus)
            .key_context("DeepseekChatImportDialog")
            .w(px(380.0))
            .max_w((viewport.width - px(48.0)).max(px(0.0)))
            .max_h((viewport.height - px(48.0)).max(px(0.0)))
            .overflow_hidden()
            .rounded(px(radius::PANEL))
            .bg(palette.alias_bg_layer_2)
            .shadow(card_shadow)
            .text_color(palette.alias_label_primary)
            .flex()
            .flex_col()
            .gap(px(20.0))
            .pb(px(24.0))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(24.0))
                            .pt(px(22.0))
                            .pb(px(12.0))
                            .child(
                                div()
                                    .text_size(px(16.0))
                                    .line_height(px(24.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(palette.alias_label_primary)
                                    .child(title),
                            )
                            .child(close),
                    )
                    .when(include_description, |content| {
                        content.child(
                            div()
                                .px(px(24.0))
                                .text_size(px(14.0))
                                .line_height(px(22.0))
                                .text_color(palette.alias_label_primary)
                                .child(description),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .mt(px(20.0))
                            .px(px(24.0))
                            .child(body),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(24.0))
                    .child(footer),
            )
            .into_any_element();

        div()
            .id("deepseek-chat-import-modal-root")
            .w(viewport.width)
            .h(viewport.height)
            .bg(palette.alias_bg_mask_1)
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    if this.model.picker_open {
                        this.model.close_picker();
                        cx.emit(ImportUiAction::PickerOpen(false));
                    } else {
                        this.close(cx);
                    }
                    cx.notify();
                }
            }))
            .child(card)
    }

    fn render_done(
        &mut self,
        result: super::wire::DeepseekChatImportResult,
        workspace: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = cx.theme().palette;
        let lines = summary_lines(&result, &workspace, self.copy);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .text_size(px(14.0))
            .line_height(px(22.0))
            .text_color(palette.alias_label_primary)
            .children(lines.into_iter().map(|line| div().child(line)))
            .into_any_element();
        let footer = self
            .render_primary_button(
                "deepseek-chat-import-done",
                self.copy.t("dialog.done").to_owned(),
                true,
                cx,
                |this, cx| this.close(cx),
            )
            .into_any_element();
        self.render_modal_chrome(window, cx, body, footer, false)
    }

    fn render_editing_or_running(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if !self.initial_focus_done {
            self.file_focus.focus(window);
            self.initial_focus_done = true;
        }
        let palette = cx.theme().palette;
        let running = self.model.running();
        let progress_text = match self.model.state {
            DialogState::Running { progress } => running_text(progress, self.copy),
            _ => self.copy.t("dialog.import").to_owned(),
        };
        let file_row = self.render_file_row(cx).into_any_element();
        let workspace_row = self.render_workspace_row(cx).into_any_element();
        let state = self.model.state.clone();
        let progress_label = progress_text.clone();
        let body = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .min_h(px(32.0))
                            .child(
                                div()
                                    .w(px(72.0))
                                    .flex_none()
                                    .text_size(px(13.0))
                                    .line_height(px(20.0))
                                    .text_color(palette.alias_label_secondary)
                                    .child(self.copy.t("dialog.file")),
                            )
                            .child(div().flex_1().min_w_0().child(file_row)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .min_h(px(32.0))
                            .child(
                                div()
                                    .w(px(72.0))
                                    .flex_none()
                                    .text_size(px(13.0))
                                    .line_height(px(20.0))
                                    .text_color(palette.alias_label_secondary)
                                    .child(self.copy.t("dialog.workspace")),
                            )
                            .child(div().flex_1().min_w_0().child(workspace_row)),
                    ),
            )
            .when_some(
                match state {
                    DialogState::Running { progress } => {
                        Some(self.render_progress(progress, progress_label, palette))
                    }
                    DialogState::Editing { ref error } => error.clone().map(|error| {
                        div()
                            .mt(px(12.0))
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(palette.alias_state_error_primary)
                            .child(error)
                            .into_any_element()
                    }),
                    DialogState::Done { .. } => None,
                },
                |element, child| element.child(child),
            )
            .into_any_element();

        let cancel = self
            .render_outline_button(
                "deepseek-chat-import-cancel",
                self.copy.t("dialog.cancel").to_owned(),
                true,
                false,
                cx,
                |this, cx| this.close(cx),
            )
            .into_any_element();
        let submit_enabled = self.submit_target().is_some();
        let submit = self
            .render_primary_button(
                "deepseek-chat-import-submit",
                progress_text,
                submit_enabled,
                cx,
                |this, cx| {
                    if let Some((file, workspace)) = this.submit_target() {
                        this.model.begin_submit();
                        cx.emit(ImportUiAction::Submit { file, workspace });
                        cx.notify();
                    }
                },
            )
            .into_any_element();
        let footer = div()
            .flex()
            .gap(px(8.0))
            .child(cancel)
            .child(submit)
            .into_any_element();
        let _ = running;
        self.render_modal_chrome(window, cx, body, footer, true)
    }
}

impl Render for ImportDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.model.state.clone() {
            DialogState::Done { result, workspace } => self
                .render_done(result, workspace, window, cx)
                .into_any_element(),
            _ => self
                .render_editing_or_running(window, cx)
                .into_any_element(),
        }
    }
}

/// Open GPUI's native single-file chooser for an export archive, then read the
/// selected bytes. `PathPromptOptions` has no MIME/filter field on the supported
/// platforms, so the `.zip,application/zip` oracle input hint remains a picker
/// hint only; like the browser, the importer validates actual archive content.
pub fn prompt_for_archive(
    cx: &mut App,
    prompt: Option<SharedString>,
) -> impl std::future::Future<Output = Result<Option<ImportFileData>, String>> {
    let reply = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt,
    });
    async move {
        let paths = reply
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        let Some(path) = paths.and_then(|paths: Vec<PathBuf>| paths.into_iter().next()) else {
            return Ok(None);
        };
        let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
        Ok(Some(ImportFileData {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned()),
            bytes: std::sync::Arc::new(bytes),
        }))
    }
}
