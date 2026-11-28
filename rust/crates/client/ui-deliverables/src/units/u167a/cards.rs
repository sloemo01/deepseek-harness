//! Native turn-tail changed-files and delivered-file cards.

use std::{rc::Rc, time::Duration};

use crate::units::u167a::foundation::{
    ActiveTheme, Locale,
    gpui::{AnyElement, App, Context, Entity, Render, Timer, Window, div, prelude::*, px},
    icon,
};

use super::{
    diff::{ChangesDiffState, DiffHighlighter, FileDiffView, Retry},
    host::{PresentedHostState, PresentedOpenPhase},
    locales,
    turn::PresentedPath,
    wire::{
        ChangesSummary, WorkspaceChangedFile, basename, file_extension, grouped_count,
        resolve_workspace_path,
    },
};

pub const COLLAPSED_ROWS: usize = 4;
pub const COLLAPSED_PRESENTED_COUNT: usize = 4;

pub type OpenReview = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub type LoadChangesDiff = Rc<dyn Fn(i64, usize)>;
pub type DiffStateAt = Rc<dyn Fn(i64, usize) -> Option<ChangesDiffState>>;
pub type OpenPreview = Rc<dyn Fn(String, &mut Window, &mut App)>;
pub type RenderFileActions =
    Rc<dyn Fn(super::review::FileActionOwner, &mut Window, &mut App) -> AnyElement>;

/// File categories whose complete multicolor oracle artwork is owned by
/// `ui-primitives`. Until that cross-lane crate lands, this enum preserves the
/// exact classification decision; the renderer uses the closest monochrome product glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileType {
    Code,
    Excel,
    Folder,
    Html,
    Image,
    Markdown,
    Other,
    Pdf,
    Ppt,
    Video,
    Word,
}

pub fn classify_file_type(path: &str) -> FileType {
    let name = basename(path).to_ascii_lowercase();
    let extension = file_extension(&name).to_ascii_lowercase();
    if matches!(
        extension.as_str(),
        "scss"
            | "sass"
            | "less"
            | "vue"
            | "svelte"
            | "astro"
            | "bat"
            | "cmd"
            | "bash"
            | "c"
            | "c++"
            | "cc"
            | "cfg"
            | "cjs"
            | "clj"
            | "cljc"
            | "cljs"
            | "cmake"
            | "cpp"
            | "cs"
            | "csh"
            | "css"
            | "csx"
            | "cts"
            | "cxx"
            | "dart"
            | "dtd"
            | "edn"
            | "env"
            | "erl"
            | "es6"
            | "escript"
            | "ex"
            | "exs"
            | "fish"
            | "gemspec"
            | "go"
            | "gql"
            | "graphql"
            | "h"
            | "h++"
            | "hh"
            | "hpp"
            | "hrl"
            | "hs"
            | "hxx"
            | "ini"
            | "ipp"
            | "java"
            | "js"
            | "json"
            | "json5"
            | "jsonc"
            | "jsx"
            | "ksh"
            | "kt"
            | "kts"
            | "lhs"
            | "lua"
            | "m"
            | "mak"
            | "mjs"
            | "mk"
            | "mm"
            | "mts"
            | "node"
            | "pch"
            | "php"
            | "php3"
            | "php4"
            | "php5"
            | "phps"
            | "phtml"
            | "pl"
            | "pm"
            | "pp"
            | "proto"
            | "ps1"
            | "psm1"
            | "py"
            | "pyi"
            | "r"
            | "rb"
            | "rs"
            | "scala"
            | "sc"
            | "sh"
            | "sql"
            | "swift"
            | "toml"
            | "ts"
            | "tsx"
            | "wasm"
            | "wat"
            | "xml"
            | "yaml"
            | "yml"
            | "zig"
    ) || matches!(
        name.as_str(),
        ".bash_profile"
            | ".bashrc"
            | ".env"
            | ".gitattributes"
            | ".gitconfig"
            | ".gitignore"
            | ".gitmodules"
            | ".mailmap"
            | ".profile"
            | ".zprofile"
            | ".zshrc"
            | "bsdmakefile"
            | "cmakelists.txt"
            | "commit_editmsg"
            | "compose.yaml"
            | "compose.yml"
            | "docker-compose.yaml"
            | "docker-compose.yml"
            | "dockerfile"
            | "gemfile"
            | "gnumakefile"
            | "guardfile"
            | "makefile"
            | "npm-shrinkwrap.json"
            | "package-lock.json"
            | "package.json"
            | "podfile"
            | "rakefile"
    ) {
        return FileType::Code;
    }
    if matches!(name.as_str(), "changelog" | "contributing" | "readme") {
        return FileType::Markdown;
    }
    match extension.as_str() {
        "csv" | "tsv" | "xls" | "xlsx" | "xlsm" | "xlsb" | "xlt" | "xltx" | "xltm" | "ods"
        | "ots" | "fods" | "numbers" => FileType::Excel,
        "html" | "htm" => FileType::Html,
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "avif" | "bmp" | "ico" | "tif"
        | "tiff" | "heic" | "heif" => FileType::Image,
        "md" | "mdx" | "markdown" => FileType::Markdown,
        "pdf" => FileType::Pdf,
        "ppt" | "pptx" | "key" => FileType::Ppt,
        "mp4" | "mov" | "m4v" | "webm" | "mkv" | "avi" | "mpg" | "mpeg" => FileType::Video,
        "doc" | "docx" | "rtf" | "odt" | "pages" => FileType::Word,
        _ => FileType::Other,
    }
}

fn file_type_color(kind: FileType, cx: &App) -> crate::units::u167a::foundation::gpui::Rgba {
    let p = cx.theme().palette;
    match kind {
        FileType::Code | FileType::Html | FileType::Markdown => p.alias_brand_primary,
        FileType::Excel => p.alias_state_success_primary,
        FileType::Folder => p.alias_state_warn_label,
        FileType::Image | FileType::Video => crate::units::u167a::foundation::gpui::rgb(0x8b76f6),
        FileType::Pdf => p.alias_state_error_primary,
        FileType::Ppt => p.alias_state_warn_primary,
        FileType::Word => p.alias_state_business_primary,
        FileType::Other => p.alias_label_caption,
    }
}

fn file_type_icon(path: &str, size: f32, cx: &App) -> impl IntoElement {
    let kind = classify_file_type(path);
    let glyph = match kind {
        FileType::Code | FileType::Html | FileType::Markdown => "code-outline",
        FileType::Folder => "folder-close",
        _ => "deliver-doc",
    };
    icon(glyph).size(size).color(file_type_color(kind, cx))
}

fn count_pair(added: i64, deleted: i64, locale: Locale, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_none()
        .gap(px(6.0))
        .child(
            div()
                .text_color(p.alias_state_success_primary)
                .child(locales::tr(
                    locale,
                    "changes.added",
                    &[("count", grouped_count(added))],
                )),
        )
        .child(
            div()
                .text_color(p.alias_state_error_primary)
                .child(locales::tr(
                    locale,
                    "changes.deleted",
                    &[("count", grouped_count(deleted))],
                )),
        )
        .into_any_element()
}

fn file_counts(file: &WorkspaceChangedFile, locale: Locale, cx: &App) -> AnyElement {
    if file.binary {
        return div()
            .child(locales::message(locale, "changes.binary"))
            .into_any_element();
    }
    if file.oversized {
        return div()
            .child(locales::message(locale, "changes.oversized"))
            .into_any_element();
    }
    count_pair(file.added, file.deleted, locale, cx)
}

/// The changed-files card. Hovering a header/row for 500ms opens its native
/// preview overlay; moving away cancels dwell or dismisses the card.
pub struct ChangedFilesCard {
    pub seq: i64,
    pub summary: ChangesSummary,
    pub locale: Locale,
    expanded: bool,
    preview_index: Option<usize>,
    preview_generation: u64,
    open_review: OpenReview,
    load_diff: LoadChangesDiff,
    diff_state: DiffStateAt,
    highlighter: Option<DiffHighlighter>,
}

impl ChangedFilesCard {
    pub fn new(
        seq: i64,
        summary: ChangesSummary,
        locale: Locale,
        open_review: OpenReview,
        load_diff: LoadChangesDiff,
        diff_state: DiffStateAt,
        highlighter: Option<DiffHighlighter>,
    ) -> Self {
        Self {
            seq,
            summary,
            locale,
            expanded: false,
            preview_index: None,
            preview_generation: 0,
            open_review,
            load_diff,
            diff_state,
            highlighter,
        }
    }

    fn arm_preview(&mut self, index: usize, cx: &mut Context<Self>) {
        self.preview_generation = self.preview_generation.wrapping_add(1);
        let generation = self.preview_generation;
        let load = self.load_diff.clone();
        let seq = self.seq;
        cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_millis(500)).await;
            let _ = this.update(cx, |card, cx| {
                if card.preview_generation == generation {
                    card.preview_index = Some(index);
                    load(seq, index);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn cancel_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_generation = self.preview_generation.wrapping_add(1);
        if self.preview_index.take().is_some() {
            cx.notify();
        }
    }
}

impl Render for ChangedFilesCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let ty = theme.typography.clone();
        let locale = self.locale;
        let single = (self.summary.total == 1)
            .then(|| self.summary.files.first())
            .flatten();
        let foldable = self.summary.files.len() > COLLAPSED_ROWS;
        let rows = if foldable && !self.expanded {
            &self.summary.files[..COLLAPSED_ROWS.min(self.summary.files.len())]
        } else {
            self.summary.files.as_slice()
        };
        let title = if let Some(file) = single {
            locales::tr(
                locale,
                "changes.singleTitle",
                &[("name", basename(&file.path).to_owned())],
            )
        } else {
            locales::tr(
                locale,
                "changes.title",
                &[("count", self.summary.total.to_string())],
            )
        };
        let stat = single.map_or_else(
            || count_pair(self.summary.added, self.summary.deleted, locale, cx),
            |file| file_counts(file, locale, cx),
        );
        let open_review = self.open_review.clone();
        let mut header = div()
            .id("changed-files-header")
            .flex()
            .items_center()
            .gap(px(10.0))
            .w_full()
            .min_w_0()
            .h(px(60.0))
            .px(px(10.0))
            .py(px(8.0))
            .bg(p.alias_card_fill)
            .cursor_pointer()
            .hover(move |s| s.bg(p.alias_card_fill_hover))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(40.0))
                    .rounded(px(10.0))
                    .border(px(0.5))
                    .border_color(p.alias_border_l1)
                    .bg(p.alias_card_tile_fill)
                    .child(if single.is_some() {
                        file_type_icon(&single.expect("single checked").path, 20.0, cx)
                            .into_any_element()
                    } else {
                        icon("code-outline")
                            .size(20.0)
                            .color(p.alias_brand_primary)
                            .into_any_element()
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.0))
                            .font_weight(crate::units::u167a::foundation::gpui::FontWeight::MEDIUM)
                            .line_height(px(20.0))
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .text_size(px(10.0))
                            .line_height(px(16.0))
                            .font_family(ty.code_family.clone())
                            .text_color(p.alias_label_tertiary)
                            .child(stat),
                    ),
            )
            .on_click(move |_, window, cx| open_review(0, window, cx));
        if single.is_some() {
            header = header.on_hover(cx.listener(|this, over: &bool, window, cx| {
                if *over {
                    this.arm_preview(0, cx);
                } else {
                    this.cancel_preview(cx);
                }
                let _ = window;
            }));
        }
        let mut card = div()
            .relative()
            .flex()
            .flex_col()
            .min_w_0()
            .mt(px(4.0))
            .overflow_hidden()
            .border(px(0.5))
            .border_color(if single.is_some() {
                p.alias_border_l1
            } else {
                p.alias_border_l2
            })
            .rounded(px(16.0))
            .bg(p.alias_bg_layer_1)
            .text_color(p.alias_label_primary)
            .font_family(ty.text_family.clone())
            .child(header);
        if single.is_none() {
            let mut list = div()
                .flex()
                .flex_col()
                .border_t(px(0.5))
                .border_color(p.alias_border_l2);
            for (index, file) in rows.iter().enumerate() {
                let open_review = self.open_review.clone();
                list = list.child(
                    div()
                        .id(("changed-file-row", index))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .w_full()
                        .min_w_0()
                        .min_h(px(24.0))
                        .pl(px(14.0))
                        .pr(px(18.0))
                        .py(px(7.0))
                        .text_size(px(11.0))
                        .line_height(px(18.0))
                        .font_family(ty.code_family.clone())
                        .text_color(p.alias_label_tertiary)
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(ty.text_family.clone())
                                .text_size(px(12.0))
                                .child(file.display.clone()),
                        )
                        .child(file_counts(file, locale, cx))
                        .on_click(move |_, window, cx| open_review(index, window, cx))
                        .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                            if *over {
                                this.arm_preview(index, cx);
                            } else {
                                this.cancel_preview(cx);
                            }
                        })),
                );
            }
            card = card.child(list);
        }
        if foldable {
            let expanded = self.expanded;
            card = card.child(
                div()
                    .id("changed-files-toggle")
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .w_full()
                    .pl(px(14.0))
                    .pr(px(18.0))
                    .py(px(10.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_tertiary)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .child(if expanded {
                        locales::message(locale, "changes.collapse").to_owned()
                    } else {
                        locales::tr(
                            locale,
                            "changes.all",
                            &[("count", self.summary.files.len().to_string())],
                        )
                    })
                    .child(
                        icon(if expanded {
                            "chevron-up-outline"
                        } else {
                            "chevron-down-outline"
                        })
                        .size(14.0),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.expanded = !this.expanded;
                        cx.notify();
                    })),
            );
        }
        if let Some(index) = self.preview_index {
            let file = &self.summary.files[index.min(self.summary.files.len().saturating_sub(1))];
            let display = resolve_workspace_path(Some(&self.summary.cwd), &file.path);
            let state = (self.diff_state)(self.seq, index);
            let retry: Retry = {
                let load = self.load_diff.clone();
                let seq = self.seq;
                Rc::new(move |_, _| load(seq, index))
            };
            let preview_entity = cx.new(|_| {
                FileDiffView::new(state, false, false, retry, locale, self.highlighter.clone())
            });
            let mut preview = div()
                .id("changed-file-hover-preview")
                .absolute()
                .left(px(24.0))
                .right(px(24.0))
                .top(px(68.0))
                .max_h(px(420.0))
                .overflow_hidden()
                .rounded(px(16.0))
                .bg(p.alias_bg_layer_1)
                .shadow(cx.theme().elevation_panel(p.alias_border_l2))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.0))
                        .h(px(38.0))
                        .pl(px(8.0))
                        .pr(px(6.0))
                        .border_b(px(0.5))
                        .border_color(p.alias_border_l3)
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .font_family(ty.code_family.clone())
                                .text_size(px(12.0))
                                .line_height(px(20.0))
                                .text_color(p.alias_label_tertiary)
                                .child(display),
                        ),
                )
                .child(preview_entity);
            preview = preview.on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !*over {
                    this.cancel_preview(cx);
                }
            }));
            card =
                card.child(crate::units::u167a::foundation::gpui::deferred(preview).priority(20));
        }
        card
    }
}

fn card_description(description: Option<&str>, fallback: String) -> String {
    let Some(description) = description else {
        return fallback;
    };
    let mut text = description.trim_end().to_owned();
    loop {
        let (close, open) = if text.ends_with(')') {
            (')', '(')
        } else if text.ends_with('）') {
            ('）', '（')
        } else {
            break;
        };
        let mut depth = 0usize;
        let mut open_at = None;
        for (at, ch) in text.char_indices().rev() {
            if ch == close {
                depth += 1;
            } else if ch == open {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    open_at = Some(at);
                    break;
                }
            }
        }
        let Some(at) = open_at else { break };
        text = text[..at].trim_end().to_owned();
    }
    if text.trim().is_empty() {
        fallback
    } else {
        text.trim().to_owned()
    }
}

pub struct DeliveredFilesCard {
    pub files: Vec<PresentedPath>,
    pub session_id: String,
    pub cwd: Option<String>,
    pub host: PresentedHostState,
    pub phases: std::collections::HashMap<String, PresentedOpenPhase>,
    pub locale: Locale,
    expanded: bool,
    open_preview: OpenPreview,
    render_actions: Option<RenderFileActions>,
}

impl DeliveredFilesCard {
    pub fn new(
        files: Vec<PresentedPath>,
        session_id: String,
        cwd: Option<String>,
        host: PresentedHostState,
        phases: std::collections::HashMap<String, PresentedOpenPhase>,
        locale: Locale,
        open_preview: OpenPreview,
        render_actions: Option<RenderFileActions>,
    ) -> Self {
        Self {
            files,
            session_id,
            cwd,
            host,
            phases,
            locale,
            expanded: false,
            open_preview,
            render_actions,
        }
    }
}

impl Render for DeliveredFilesCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let ty = theme.typography.clone();
        let locale = self.locale;
        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .min_w_0()
            .mt(px(4.0))
            .font_family(ty.text_family.clone());
        if matches!(self.host, PresentedHostState::Error) {
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_secondary)
                    .child(locales::message(locale, "presented.hostError"))
                    .child(
                        div()
                            .id("presented-host-retry")
                            .px(px(10.0))
                            .py(px(3.0))
                            .rounded(px(8.0))
                            .bg(p.alias_interactive_bg_hover)
                            .cursor_pointer()
                            .child(locales::message(locale, "presented.retry")),
                    ),
            );
        } else if matches!(&self.host, PresentedHostState::Host(host) if !host.available) {
            root = root.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_secondary)
                    .child(locales::message(locale, "presented.unavailable")),
            );
        }
        let collapsible = self.files.len() > COLLAPSED_PRESENTED_COUNT;
        let files = if collapsible && !self.expanded {
            &self.files[..COLLAPSED_PRESENTED_COUNT]
        } else {
            self.files.as_slice()
        };
        let mut grid = div()
            .grid()
            .grid_cols(if self.files.len() == 1 { 1 } else { 2 })
            .gap(px(10.0))
            .min_w_0();
        for file in files {
            let url = super::wire::presented_file_url(&self.session_id, file.seq, file.index);
            let phase = self.phases.get(&url).copied();
            let name = basename(&file.path).to_owned();
            let extension = file_extension(&name).to_uppercase();
            let metadata = if extension.is_empty() {
                locales::message(locale, "presented.file").to_owned()
            } else {
                extension
            };
            let host_manager = match &self.host {
                PresentedHostState::Host(host) => host.file_manager,
                _ => None,
            };
            let status = if phase.is_none() {
                card_description(file.description.as_deref(), metadata)
            } else {
                let key = match (phase, host_manager) {
                    (Some(PresentedOpenPhase::Opening), _) => "presented.opening",
                    (
                        Some(PresentedOpenPhase::Revealing),
                        Some(super::wire::FileManager::Directory) | None,
                    ) => "presented.directoryOpening",
                    (Some(PresentedOpenPhase::Revealing), _) => "presented.revealing",
                    (Some(PresentedOpenPhase::Error), _) => "presented.error",
                    (
                        Some(PresentedOpenPhase::RevealError),
                        Some(super::wire::FileManager::Directory) | None,
                    ) => "presented.directoryError",
                    (Some(PresentedOpenPhase::RevealError), _) => "presented.revealError",
                    (Some(PresentedOpenPhase::NativeUnavailable), _) => {
                        "presented.nativeUnavailable"
                    }
                    (None, _) => unreachable!(),
                };
                locales::message(locale, key).to_owned()
            };
            let resolved = resolve_workspace_path(self.cwd.as_deref(), &file.path);
            let open_preview = self.open_preview.clone();
            let preview_path = file.path.clone();
            let error = matches!(
                phase,
                Some(
                    PresentedOpenPhase::Error
                        | PresentedOpenPhase::RevealError
                        | PresentedOpenPhase::NativeUnavailable
                )
            );
            let mut card = div()
                .id(("presented-file", (file.seq * 1_000_000 + file.index) as u64))
                .relative()
                .flex()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .h(px(60.0))
                .px(px(10.0))
                .py(px(8.0))
                .overflow_hidden()
                .border(px(0.5))
                .border_color(p.alias_border_l1)
                .rounded(px(16.0))
                .bg(p.alias_card_fill)
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_card_fill_hover))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(40.0))
                        .rounded(px(10.0))
                        .border(px(0.5))
                        .border_color(p.alias_border_l1)
                        .bg(p.alias_card_tile_fill)
                        .text_color(p.alias_link)
                        .child(file_type_icon(&file.path, 20.0, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .flex_col()
                                .justify_center()
                                .gap(px(2.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(13.0))
                                        .font_weight(crate::units::u167a::foundation::gpui::FontWeight::MEDIUM)
                                        .line_height(px(20.0))
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(10.0))
                                        .line_height(px(16.0))
                                        .text_color(if error { p.alias_state_error_primary } else { p.alias_label_tertiary })
                                        .child(status),
                                ),
                        ),
                )
                .on_click(move |_, window, cx| open_preview(preview_path.clone(), window, cx));
            if let Some(render_actions) = &self.render_actions {
                let owner = super::review::FileActionOwner {
                    action_url: url,
                    available: matches!(&self.host, PresentedHostState::Host(host) if host.available),
                    pending: matches!(
                        phase,
                        Some(PresentedOpenPhase::Opening | PresentedOpenPhase::Revealing)
                    ),
                };
                let actions = render_actions(owner, _window, cx);
                card = card.child(actions);
            }
            let _ = resolved;
            grid = grid.child(card);
        }
        root = root.child(grid);
        if collapsible {
            let expanded = self.expanded;
            root = root.child(
                div()
                    .id("presented-toggle")
                    .mx_auto()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(11.0))
                    .py(px(1.0))
                    .rounded(px(8.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_tertiary)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .child(if expanded {
                        locales::message(locale, "presented.collapse").to_owned()
                    } else {
                        locales::tr(
                            locale,
                            "presented.all",
                            &[("count", self.files.len().to_string())],
                        )
                    })
                    .child(
                        icon(if expanded {
                            "chevron-up-outline"
                        } else {
                            "chevron-down-outline"
                        })
                        .size(14.0),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.expanded = !this.expanded;
                        cx.notify();
                    })),
            );
        }
        root
    }
}

/// Composite turn-tail: changed-files card first when its served summary lists
/// files, then declared deliveries. The integration updates it from the stores.
pub struct DeliverablesTailView {
    pub changes: Option<(i64, Entity<ChangedFilesCard>)>,
    pub delivered: Option<Entity<DeliveredFilesCard>>,
}

impl Render for DeliverablesTailView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .when_some(
                self.changes.as_ref().map(|(_, card)| card.clone()),
                |d, card| d.child(card),
            )
            .when_some(
                self.delivered.as_ref().map(|card| card.clone()),
                |d, card| d.child(card),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_types_match_traditional_oracle_rules() {
        assert_eq!(classify_file_type("x/README"), FileType::Markdown);
        assert_eq!(classify_file_type("x/book.xlsx"), FileType::Excel);
        assert_eq!(classify_file_type("x/page.HTM"), FileType::Html);
        assert_eq!(classify_file_type("x/photo.heic"), FileType::Image);
        assert_eq!(classify_file_type("x/main.rs"), FileType::Code);
        assert_eq!(classify_file_type("x/unknown"), FileType::Other);
    }

    #[test]
    fn descriptions_drop_one_trailing_parenthetical() {
        assert_eq!(
            card_description(Some("Report (final)"), "PDF".into()),
            "Report"
        );
        assert_eq!(card_description(Some("（中文）"), "PDF".into()), "PDF");
        assert_eq!(card_description(None, "PDF".into()), "PDF");
    }
}
