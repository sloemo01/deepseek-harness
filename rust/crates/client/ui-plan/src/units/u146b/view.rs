use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    components::truncated,
    gpui::{
        AnyElement, App, Context, Div, ElementId, FontWeight, Path, PathBuilder, Pixels, Point,
        Render, Rgba, SharedString, Stateful, Task, Window, canvas, div, prelude::*, px,
    },
    icon,
    metrics::radius,
};

use super::{
    Plan,
    behavior::{
        PlanChipState, PlanReviewStore, automatic_review_open, chip_target, review_identity,
    },
    copy::message,
    plugin::{ExitPlanMode, OpenReviewCallback, PlanReview},
};

pub type OpenPlan = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub type Action = Rc<dyn Fn(&mut Window, &mut App)>;

struct TextTooltip(SharedString);

impl Render for TextTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded_md()
            .max_w(px(360.))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(12.))
            .child(self.0.clone())
    }
}

fn press(body: Div, id: impl Into<ElementId>, run: Action, cx: &App) -> Stateful<Div> {
    let keyboard = run.clone();
    body.id(id)
        .focusable()
        .tab_index(0)
        .focus_ring_inset(cx)
        .cursor_pointer()
        .on_click(move |_, window, cx| run(window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                keyboard(window, cx);
            }
        })
}

fn mix(from: Rgba, to: Rgba, t: f32) -> Rgba {
    let channel = |a: f32, b: f32| a + (b - a) * t;
    Rgba {
        r: channel(from.r, to.r),
        g: channel(from.g, to.g),
        b: channel(from.b, to.b),
        a: channel(from.a, to.a),
    }
}

/// File categories used by this package's two plan surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanFileIconKind {
    Markdown,
    Other,
}

const FILE_BODY: &str = "M8.48924 28H19.5108C21.6479 28 22.7165 28 23.5594 27.6509C24.6833 27.1853 25.5762 26.2924 26.0417 25.1685C26.3909 24.3256 26.3909 23.257 26.3909 21.1199V8.79443C26.3909 8.32877 26.3909 8.09593 26.3471 7.87507C26.2887 7.58058 26.173 7.30042 26.0067 7.05048C25.882 6.86303 25.7177 6.69799 25.3893 6.36792L20.0611 1.01354C19.7304 0.681235 19.5651 0.515081 19.3769 0.38885C19.126 0.220541 18.8443 0.103463 18.5481 0.0443412C18.3259 0 18.0915 0 17.6226 0H8.48924C6.35209 0 5.28351 0 4.4406 0.349145C3.31672 0.814671 2.4238 1.70759 1.95828 2.83147C1.60913 3.67438 1.60913 4.74296 1.60913 6.88011V21.1199C1.60913 23.257 1.60913 24.3256 1.95828 25.1685C2.4238 26.2924 3.31672 27.1853 4.4406 27.6509C5.28351 28 6.35209 28 8.48924 28Z";
const FILE_FOLD: &str = "M26.3909 7.37445L19.0525 0V3.77445C19.0525 4.89271 19.0525 5.45184 19.2352 5.89289C19.4788 6.48096 19.946 6.94818 20.5341 7.19176C20.9751 7.37445 21.5342 7.37445 22.6525 7.37445H26.3909Z";
const MARKDOWN_MARK: &str = "M8.7588 19.5V14.6H9.8998L11.9298 17.932H11.3278L13.3018 14.6H14.4428L14.4568 19.5H13.1828L13.1688 16.539H13.3858L11.9088 19.017H11.2928L9.7738 16.539H10.0398V19.5H8.7588ZM15.4375 19.5V14.6H17.7545C18.2958 14.6 18.7718 14.7003 19.1825 14.901C19.5932 15.1017 19.9128 15.384 20.1415 15.748C20.3748 16.112 20.4915 16.546 20.4915 17.05C20.4915 17.5493 20.3748 17.9833 20.1415 18.352C19.9128 18.716 19.5932 18.9983 19.1825 19.199C18.7718 19.3997 18.2958 19.5 17.7545 19.5H15.4375ZM16.8235 18.394H17.6985C17.9785 18.394 18.2212 18.3427 18.4265 18.24C18.6365 18.1327 18.7998 17.9787 18.9165 17.778C19.0332 17.5727 19.0915 17.33 19.0915 17.05C19.0915 16.7653 19.0332 16.5227 18.9165 16.322C18.7998 16.1213 18.6365 15.9697 18.4265 15.867C18.2212 15.7597 17.9785 15.706 17.6985 15.706H16.8235V18.394Z";

#[derive(Clone, Copy, Debug, PartialEq)]
enum PathToken {
    Command(char),
    Number(f32),
}

fn lex_path(data: &str) -> Option<Vec<PathToken>> {
    let bytes = data.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() || byte == b',' {
            index += 1;
        } else if byte.is_ascii_alphabetic() {
            tokens.push(PathToken::Command(char::from(byte)));
            index += 1;
        } else {
            let start = index;
            if matches!(byte, b'+' | b'-') {
                index += 1;
            }
            let mut digits = false;
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                digits = true;
                index += 1;
            }
            if index < bytes.len() && bytes[index] == b'.' {
                index += 1;
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    digits = true;
                    index += 1;
                }
            }
            if !digits {
                return None;
            }
            tokens.push(PathToken::Number(data[start..index].parse().ok()?));
        }
    }
    Some(tokens)
}

fn take_numbers(tokens: &[PathToken], index: &mut usize, count: usize) -> Option<Vec<f32>> {
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        let Some(PathToken::Number(value)) = tokens.get(*index) else {
            return None;
        };
        values.push(*value);
        *index += 1;
    }
    Some(values)
}

fn file_path(
    data: &str,
    origin: Point<Pixels>,
    scale: f32,
    mark_transform: bool,
) -> Option<Path<Pixels>> {
    let tokens = lex_path(data)?;
    let mut builder = PathBuilder::fill();
    let mut index = 0;
    let mut command = ' ';
    let mut current = (0.0, 0.0);
    let at = |x: f32, y: f32| {
        let (x, y) = if mark_transform {
            (14.0 + 1.22 * (x - 14.0), 16.0 + 1.22 * (y - 16.0))
        } else {
            (x, y)
        };
        Point {
            x: px(f32::from(origin.x) + x * scale),
            y: px(f32::from(origin.y) + y * scale),
        }
    };
    while index < tokens.len() {
        if let PathToken::Command(next) = tokens[index] {
            command = next;
            index += 1;
            if command == 'Z' {
                builder.close();
                continue;
            }
        }
        match command {
            'M' | 'L' => {
                let values = take_numbers(&tokens, &mut index, 2)?;
                let (x, y) = (values[0], values[1]);
                if command == 'M' {
                    builder.move_to(at(x, y));
                    command = 'L';
                } else {
                    builder.line_to(at(x, y));
                }
                current = (x, y);
            }
            'H' => {
                let values = take_numbers(&tokens, &mut index, 1)?;
                current.0 = values[0];
                builder.line_to(at(current.0, current.1));
            }
            'V' => {
                let values = take_numbers(&tokens, &mut index, 1)?;
                current.1 = values[0];
                builder.line_to(at(current.0, current.1));
            }
            'C' => {
                let values = take_numbers(&tokens, &mut index, 6)?;
                builder.cubic_bezier_to(
                    at(values[4], values[5]),
                    at(values[0], values[1]),
                    at(values[2], values[3]),
                );
                current = (values[4], values[5]);
            }
            _ => return None,
        }
    }
    builder.build().ok()
}

/// Native rendering of the primitive `FileTypeIcon` artwork needed by this
/// package. Only the document body/fold and the exact mark required here are
/// implemented; the coordinates and transforms are the primitive SVG data.
pub fn file_type_icon(kind: PlanFileIconKind, size: f32, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    let body = match kind {
        PlanFileIconKind::Markdown => p.static_deepseek_500,
        PlanFileIconKind::Other => p.static_neutral_bluish_300,
    };
    let fold = match kind {
        PlanFileIconKind::Markdown => Rgba {
            a: p.static_neutral_00.a * 0.7,
            ..p.static_neutral_00
        },
        PlanFileIconKind::Other => p.static_neutral_400,
    };
    let mark = p.static_neutral_00;
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = f32::from(bounds.size.width) / 28.0;
            for (data, color, transformed) in [(FILE_BODY, body, false), (FILE_FOLD, fold, false)] {
                if let Some(path) = file_path(data, bounds.origin, scale, transformed) {
                    window.paint_path(path, color);
                }
            }
            if kind == PlanFileIconKind::Markdown
                && let Some(path) = file_path(MARKDOWN_MARK, bounds.origin, scale, true)
            {
                window.paint_path(path, mark);
            }
        },
    )
    .flex_none()
    .size(px(size))
}

/// Persistent transcript cards in invocation order. An empty collection renders nothing.
pub fn cards(plans: &[Plan], locale: Locale, open: OpenPlan, cx: &App) -> Option<Div> {
    if plans.is_empty() {
        return None;
    }
    let p = cx.theme().palette;
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(plans.iter().map(|plan| {
                let id = plan.call_id.clone();
                let open = open.clone();
                press(
                    div()
                        .flex()
                        .w_full()
                        .min_w_0()
                        .h(px(60.))
                        .items_center()
                        .gap(px(10.))
                        .px(px(10.))
                        .py(px(8.))
                        .border(px(0.5))
                        .border_color(p.alias_border_l1)
                        .rounded(px(radius::LG))
                        .bg(p.alias_card_fill)
                        .text_color(p.alias_label_primary)
                        .child(
                            div()
                                .flex_none()
                                .size(px(40.))
                                .rounded(px(10.))
                                .bg(p.alias_card_tile_fill)
                                .border(px(0.5))
                                .border_color(p.alias_border_l1)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(file_type_icon(PlanFileIconKind::Markdown, 20., cx)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    truncated(plan.title.clone())
                                        .text_size(px(13.))
                                        .line_height(px(20.))
                                        .font_weight(FontWeight::MEDIUM),
                                )
                                .child(
                                    truncated(message(locale, "preview.document"))
                                        .text_size(px(10.))
                                        .line_height(px(16.))
                                        .text_color(p.alias_label_tertiary),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .h(px(28.))
                                .px(px(8.))
                                .py(px(4.))
                                .rounded(px(radius::SM))
                                .border(px(0.5))
                                .border_color(p.alias_border_l3)
                                .bg(p.alias_button_floating_fill)
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .child(message(locale, "preview.action")),
                        ),
                    (
                        ElementId::from("plan-card"),
                        SharedString::from(plan.call_id.clone()),
                    ),
                    Rc::new(move |window, cx| open(&id, window, cx)),
                    cx,
                )
                .hover(move |style| style.bg(p.alias_card_fill_hover))
            })),
    )
}

/// Stateful native counterpart of `PlanReviewOpen`. The Session-scoped store
/// handle is supplied by the Slots integration; this entity only owns the
/// current mounted fact and renders the always-available manual opener.
pub struct PlanReviewOpenView {
    review: PlanReview,
    request_key: String,
    identity: String,
    store: PlanReviewStore,
    open_review: OpenReviewCallback,
    sidebar_mounted: bool,
    locale: Locale,
}

impl PlanReviewOpenView {
    pub fn new(
        review: PlanReview,
        request_key: impl Into<String>,
        store: PlanReviewStore,
        open_review: OpenReviewCallback,
        locale: Locale,
    ) -> Self {
        let request_key = request_key.into();
        let identity = review_identity(review.call_id.as_deref(), &request_key);
        Self {
            review,
            request_key,
            identity,
            store,
            open_review,
            sidebar_mounted: false,
            locale,
        }
    }

    /// Feed the reactive right-sidebar mounted fact. The first transition to a
    /// mounted Session performs the one automatic open in the same ordering as
    /// the React effect: navigate first, then record the identity.
    pub fn update_sidebar_mounted(&mut self, mounted: bool, cx: &mut Context<Self>) {
        if self.sidebar_mounted == mounted {
            return;
        }
        self.sidebar_mounted = mounted;
        let store = self.store.clone();
        let identity = self.identity.clone();
        let review = self.review.clone();
        let request_key = self.request_key.clone();
        let open_review = self.open_review.clone();
        automatic_review_open(&store, &identity, mounted, move || {
            open_review(&review, &request_key);
        });
        cx.notify();
    }
}

impl Render for PlanReviewOpenView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let review = self.review.clone();
        let request_key = self.request_key.clone();
        let open_review = self.open_review.clone();
        review_link(
            self.locale,
            Rc::new(move |_, _| open_review(&review, &request_key)),
            cx,
        )
    }
}

/// Manual opener for a logged or temporary pending-review document.
pub fn review_link(locale: Locale, open: Action, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    let label: SharedString = message(locale, "preview.open").into();
    press(
        div()
            .flex()
            .gap(px(4.))
            .items_center()
            .text_color(p.alias_label_secondary)
            .child(message(locale, "preview.full"))
            .child(icon("chevron-right-outline").size(14.)),
        "plan-review-full",
        open,
        cx,
    )
    .tooltip(move |_, cx: &mut App| cx.new(|_| TextTooltip(label.clone())).into())
    .hover(move |style| style.text_color(p.alias_label_primary))
}

/// Host projection for the plan-mode chip. `None` means the projection itself
/// is unavailable and the component renders nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanProjection {
    pub active: bool,
    pub pending: bool,
}

/// Stateful native counterpart of `PlanChip`. Dropping the entity cancels the
/// in-flight command future, the native equivalent of the React `aliveRef`
/// late-settlement guard.
pub struct PlanChipView {
    projection: Option<PlanProjection>,
    locked: bool,
    locale: Locale,
    state: PlanChipState,
    exit_plan_mode: Option<ExitPlanMode>,
    exit_task: Option<Task<()>>,
}

impl PlanChipView {
    pub fn new(locale: Locale, exit_plan_mode: ExitPlanMode) -> Self {
        Self {
            projection: None,
            locked: false,
            locale,
            state: PlanChipState::default(),
            exit_plan_mode: Some(exit_plan_mode),
            exit_task: None,
        }
    }

    /// Feed the host-computed projection and composer lock. Both are inputs;
    /// the chip never treats its in-flight click as optimistic plan state.
    pub fn update_projection(
        &mut self,
        projection: Option<PlanProjection>,
        locked: bool,
        cx: &mut Context<Self>,
    ) {
        if self.projection == projection && self.locked == locked {
            return;
        }
        self.projection = projection;
        self.locked = locked;
        cx.notify();
    }

    pub fn state(&self) -> &PlanChipState {
        &self.state
    }

    fn exit(&mut self, cx: &mut Context<Self>) {
        let Some(projection) = self.projection else {
            return;
        };
        if !self
            .state
            .begin_exit(projection.active, projection.pending, self.locked)
        {
            return;
        }
        cx.notify();
        let Some(exit_plan_mode) = &self.exit_plan_mode else {
            return;
        };
        let exit = exit_plan_mode();
        self.exit_task = Some(cx.spawn(async move |entity, cx| {
            let result = exit.await;
            let _ = entity.update(cx, |this, cx| {
                let failure = match result {
                    Ok(failure) => failure,
                    Err(reason) => Some(reason.user_message()),
                };
                this.state.settle_exit(failure);
                cx.notify();
            });
        }));
    }
}

impl Render for PlanChipView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(projection) = self.projection else {
            return div().into_any_element();
        };
        let entity = cx.entity();
        mode_chip(
            projection.active,
            projection.pending,
            self.locked,
            self.state.leaving,
            self.state.error.as_deref(),
            self.locale,
            Rc::new(move |_, cx| {
                let _ = entity.update(cx, |this, cx| this.exit(cx));
            }),
            cx,
        )
        .map_or_else(|| div().into_any_element(), IntoElement::into_any_element)
    }
}

/// Composer plan-mode status.
///
/// `active` and `pending` are the host projection, not client optimism; the
/// effective target is their XOR. `leaving` is the local in-flight `/plan off`
/// promise state. Failure details stay unlocalized and are exposed as the
/// error tooltip, while the visible failure line uses plan-owned copy.
#[allow(clippy::too_many_arguments)]
pub fn mode_chip(
    active: bool,
    pending: bool,
    locked: bool,
    leaving: bool,
    failure: Option<&str>,
    locale: Locale,
    exit_plan: Action,
    cx: &App,
) -> Option<Div> {
    if !chip_target(active, pending) {
        return None;
    }
    let disabled = locked || leaving;
    let p = cx.theme().palette;
    let hover_fill = mix(
        p.alias_state_business_tertiary,
        p.alias_state_business_primary,
        0.06,
    );
    let mut rest = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(icon("plan-outline").size(14.));
    let mut close = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .opacity(0.)
        .child(icon("close-circle-fill").size(14.));
    if !disabled {
        rest = rest.group_hover("plan-mode-chip", |style| style.opacity(0.));
        close = close.group_hover("plan-mode-chip", |style| style.opacity(1.));
    }
    let chip = div()
        .group("plan-mode-chip")
        .flex()
        .items_center()
        .h(px(28.))
        .min_w(px(34.))
        .gap(px(4.))
        .px(px(8.))
        .rounded(px(radius::SM))
        .bg(p.alias_state_business_tertiary)
        .text_color(p.alias_state_business_primary)
        .text_size(px(13.))
        .line_height(px(20.))
        .font_weight(FontWeight::MEDIUM)
        .child(
            div()
                .relative()
                .flex_none()
                .size(px(14.))
                .child(rest)
                .child(close),
        )
        .child(message(locale, "chip.label"));
    let title: SharedString = message(locale, "chip.on.title").into();
    let chip = if disabled {
        chip.opacity(0.6).into_any_element()
    } else {
        press(chip, "plan-mode-exit", exit_plan, cx)
            .tooltip(move |_, cx: &mut App| cx.new(|_| TextTooltip(title.clone())).into())
            .hover(move |style| style.bg(hover_fill))
            .into_any_element()
    };
    Some(
        div()
            .flex()
            .gap(px(6.))
            .items_center()
            .child(chip)
            .children(failure.map(|reason| {
                let reason: SharedString = reason.to_owned().into();
                div()
                    .id("plan-exit-failure")
                    .text_color(p.alias_state_error_primary)
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .tooltip(move |_, cx: &mut App| cx.new(|_| TextTooltip(reason.clone())).into())
                    .child(message(locale, "chip.exitFailed"))
            })),
    )
}

/// Complete Markdown document shown by the sidebar, with a call id only when
/// it came from durable history. Temporary review documents intentionally do
/// not acquire one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewDocument<'a> {
    pub title: &'a str,
    pub markdown: &'a str,
    pub call_id: Option<&'a str>,
}

pub fn logged_document(plan: &Plan) -> PreviewDocument<'_> {
    PreviewDocument {
        title: &plan.title,
        markdown: &plan.markdown,
        call_id: Some(&plan.call_id),
    }
}

pub fn temporary_document(document: &super::plugin::PlanDocumentParams) -> PreviewDocument<'_> {
    PreviewDocument {
        title: &document.title,
        markdown: &document.markdown,
        call_id: None,
    }
}

/// Resource states relevant to the TypeScript preview branch order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceStatus {
    None,
    Loading,
    Ready,
    Failed,
}

pub enum Preview<'a> {
    Ready(PreviewDocument<'a>),
    Loading,
    Failed(Option<&'a str>),
    Unavailable,
    Expired,
}

/// Apply `PlanPreview`'s exact branch order: any document wins; temporary
/// absence is expired; otherwise resource `none`, failure, and loading states
/// decide in that order.
pub fn preview_state<'a>(
    temporary: bool,
    temporary_document: Option<PreviewDocument<'a>>,
    resource_status: ResourceStatus,
    resource_document: Option<PreviewDocument<'a>>,
    failure: Option<&'a str>,
) -> Preview<'a> {
    if let Some(document) = temporary_document.or(resource_document) {
        return Preview::Ready(document);
    }
    if temporary {
        return Preview::Expired;
    }
    match resource_status {
        ResourceStatus::None => Preview::Unavailable,
        ResourceStatus::Failed => Preview::Failed(failure),
        ResourceStatus::Loading | ResourceStatus::Ready => Preview::Loading,
    }
}

/// Scrollable read-only Markdown preview. The caller supplies the shared native
/// Markdown renderer so this crate does not duplicate the document implementation.
pub fn preview(
    state: Preview<'_>,
    compact: bool,
    locale: Locale,
    markdown: impl FnOnce(&str) -> AnyElement,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let root = div().id("plan-preview").size_full().overflow_y_scroll();
    if let Preview::Ready(document) = state {
        return root
            .pt(px(if compact { 16. } else { 20. }))
            .px(px(if compact { 18. } else { 24. }))
            .pb(px(if compact { 32. } else { 40. }))
            .text_color(p.alias_label_primary)
            .text_size(px(14.))
            .line_height(px(24.5))
            .child(markdown(document.markdown));
    }
    let (key, error) = match state {
        Preview::Ready(_) => unreachable!(),
        Preview::Loading => ("preview.loading", None),
        Preview::Unavailable => ("preview.unavailable", None),
        Preview::Expired => ("preview.expired", None),
        Preview::Failed(reason) => ("preview.failed", reason),
    };
    root.p(px(24.))
        .text_color(p.alias_label_secondary)
        .text_size(px(14.))
        .child(message(locale, key))
        .children(error.map(|error| div().child(error.to_owned())))
}

/// Sidebar tab label: decorative file icon followed by the recovered document
/// heading, or the initial localized tab title while history loads.
pub fn title(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .min_w_0()
        .child(file_type_icon(PlanFileIconKind::Other, 16., cx))
        .child(truncated(text.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_locale_has_plan_navigation_review_and_failure_copy() {
        for locale in Locale::ALL {
            for key in [
                "preview.openNamed",
                "preview.full",
                "preview.failed",
                "chip.exitFailed",
            ] {
                assert!(!message(locale, key).is_empty());
            }
        }
    }

    #[test]
    fn chip_projection_target_is_xor() {
        assert!(chip_target(true, false));
        assert!(chip_target(false, true));
        assert!(!chip_target(false, false));
        assert!(!chip_target(true, true));
    }

    #[test]
    fn primitive_file_artwork_paths_parse_to_native_paths() {
        use dsh_ui_prelude::gpui::{point, px};
        let origin = point(px(0.0), px(0.0));
        assert!(file_path(FILE_BODY, origin, 1.0, false).is_some());
        assert!(file_path(FILE_FOLD, origin, 1.0, false).is_some());
        assert!(file_path(MARKDOWN_MARK, origin, 1.0, true).is_some());
        assert!(file_path("M0 0Q1 1 2 2", origin, 1.0, false).is_none());
    }
}
