//! GPUI row presentation for the workspace browser.
//!
//! The renderers translate the `Rows.tsx` JSX node structure into native GPUI
//! elements. Framework-owned access hooks, slots, and context-menu factories are
//! supplied as already-resolved callbacks/elements at the ownership boundary;
//! all copy, status precedence, dimensions, colors, hover swaps, and row chrome
//! are implemented here.

use std::rc::Rc;
use std::time::Duration;

use dsh_ui_prelude::components::truncated;
use dsh_ui_prelude::gpui::{
    self, Animation, AnimationExt, AnyElement, App, Div, SharedString, Stateful, Transformation,
    Visibility, Window, div, prelude::*, px, radians, svg,
};
use dsh_ui_prelude::icons::{IconWeight, icon_asset_path};
use dsh_ui_prelude::{ActiveTheme, FocusRing, icon, metrics::radius};

use crate::units::u165a::locales::WorkspaceCopy;
use crate::units::u165a::tree::{GroupNode, SearchResultNode, SessionNode};
use crate::units::u165b::model::{
    DropHalf, SESSION_DRAG_TYPE, StateDotState, abbreviate_home_path, created_label, display_title,
    hover_card_statuses, hover_time_label, session_statuses, time_label,
};

pub type RowCallback = Rc<dyn Fn(&mut Window, &mut App)>;
pub type SessionCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;
pub type RenameCallback = Rc<dyn Fn(String, String, &mut Window, &mut App)>;
pub type ElementFactory = Rc<dyn Fn() -> AnyElement>;

/// Context-menu target identity passed to the browser's menu-button factory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowMenuTarget {
    Workspace {
        workspace_id: String,
        path: String,
        display_title: String,
    },
    Session {
        session_id: String,
        display_title: String,
    },
}

/// Child seats rendered by the browser root. Each factory receives the current
/// session id; action rows also know the display title through closure capture
/// at the call site, exactly as the React owner props do.
#[derive(Clone, Default)]
pub struct RowSlotFactories {
    pub leading: Option<Rc<dyn Fn(&str) -> AnyElement>>,
    pub trailing: Option<Rc<dyn Fn(&str) -> AnyElement>>,
    pub hover: Option<Rc<dyn Fn(&str) -> AnyElement>>,
    pub quick_actions: Option<Rc<dyn Fn(&str, &str) -> AnyElement>>,
    pub context_menu_button: Option<Rc<dyn Fn(RowMenuTarget, SharedString) -> AnyElement>>,
}

/// Drag wiring supplied by the tree owner. Callbacks are intentionally plain
/// rows of behavior: the GPUI adapter owns hit positions, while the owner owns
/// order reconciliation.
#[derive(Clone)]
pub struct RowDragProps {
    pub start: Rc<dyn Fn()>,
    pub active: bool,
    pub marker: Option<DropHalf>,
    pub hover: Rc<dyn Fn(DropHalf)>,
    pub drop: Rc<dyn Fn(DropHalf)>,
    pub end: Rc<dyn Fn(bool)>,
}

#[derive(Clone)]
pub struct WorkspaceRowDragProps {
    pub start: Rc<dyn Fn()>,
    pub end: Rc<dyn Fn()>,
}

/// Access decisions and callbacks of one Workspace header row.
#[derive(Clone)]
pub struct ProjectRowProps {
    pub group: GroupNode,
    pub contains_current_descendant: bool,
    pub can_create: bool,
    pub can_reorder: bool,
    pub menu_open: bool,
    pub hover_available: bool,
    pub on_toggle: RowCallback,
    pub on_create: Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub drag: Option<WorkspaceRowDragProps>,
    pub home: Option<String>,
    pub new_shortcut_label: Option<SharedString>,
    pub copy: WorkspaceCopy,
    pub slots: RowSlotFactories,
}

/// Access decisions and callbacks of one search-result row.
#[derive(Clone)]
pub struct SearchResultRowProps {
    pub result: SearchResultNode,
    pub current_id: Option<String>,
    pub can_unarchive: bool,
    pub hover_available: bool,
    pub on_open: SessionCallback,
    pub on_unarchive: SessionCallback,
    pub copy: WorkspaceCopy,
}

/// Access decisions, child seats, and callbacks of one session row.
#[derive(Clone)]
pub struct SessionRowProps {
    pub node: SessionNode,
    pub current_id: Option<String>,
    pub now: u64,
    pub can_rename: bool,
    pub can_reorder: bool,
    pub menu_open: bool,
    pub hover_available: bool,
    pub input_modality_keyboard: bool,
    pub on_open: SessionCallback,
    pub on_rename_request: RenameCallback,
    pub on_reveal: Option<Rc<dyn Fn()>>,
    pub drag: Option<RowDragProps>,
    pub home: Option<String>,
    pub copy: WorkspaceCopy,
    pub slots: RowSlotFactories,
}

fn slot() -> Div {
    div()
        .flex()
        .flex_none()
        .w(px(16.0))
        .h(px(20.0))
        .items_center()
        .justify_center()
}

fn state_dot(state: StateDotState, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    if state == StateDotState::Ongoing {
        return svg()
            .path(icon_asset_path("loading-outline", IconWeight::Regular))
            .size(px(14.0))
            .text_color(p.alias_label_tertiary)
            .with_animation(
                "workspace-row-state-running",
                Animation::new(Duration::from_millis(1500)).repeat(),
                |glyph, progress| {
                    glyph.with_transformation(Transformation::rotate(radians(progress * 360.0)))
                },
            )
            .into_any_element();
    }
    let color = match state {
        StateDotState::Done => p.alias_state_success_primary,
        StateDotState::Warning => p.alias_state_warn_primary,
        StateDotState::Error => p.alias_state_error_primary,
        StateDotState::Idle => p.alias_state_idle_primary,
        StateDotState::Ongoing => unreachable!(),
    };
    div()
        .flex_none()
        .size(px(10.0))
        .items_center()
        .justify_center()
        .child(div().size(px(6.0)).rounded_full().bg(color))
        .into_any_element()
}

fn status_dots(statuses: &[crate::units::u165b::model::SessionStatus], cx: &App) -> AnyElement {
    let mut out = div()
        .flex()
        .items_center()
        .child(state_dot(statuses[0].state, cx));
    // Screen-reader text is not visually rendered in GPUI; the labels remain in
    // the semantic model returned by `session_statuses` for platform accessibility.
    for status in statuses.iter().skip(1) {
        out = out.child(
            div()
                .absolute()
                .size(px(1.0))
                .overflow_hidden()
                .hidden()
                .child(status.label.clone()),
        );
    }
    out.into_any_element()
}

fn pinned_indicator(id: &str, copy: WorkspaceCopy, cx: &App) -> Stateful<Div> {
    let label = copy.t("row.pinned");
    slot()
        .id(SharedString::from(format!("workspace-pinned-{id}")))
        .ml(px(6.0))
        .text_color(cx.theme().palette.alias_label_caption)
        .tooltip(move |_, cx| cx.new(|_| RowTooltip(label.clone())).into())
        .child(icon("pin-fill").size(14.0))
}

struct RowTooltip(SharedString);
impl gpui::Render for RowTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .bg(p.alias_button_elevated_fill)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(p.alias_label_primary)
            .child(self.0.clone())
    }
}

fn icon_action(
    id: impl Into<gpui::ElementId>,
    glyph: &'static str,
    label: SharedString,
    action: RowCallback,
    cx: &App,
) -> Stateful<Div> {
    let hover_text = cx.theme().palette.alias_label_primary;
    let hover_bg = cx.theme().palette.alias_interactive_bg_hover;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .m(px(-4.0))
        .rounded(px(radius::XS))
        .cursor_pointer()
        .text_color(cx.theme().palette.alias_label_tertiary)
        .hover(move |style| style.text_color(hover_text).bg(hover_bg))
        .tooltip(move |_, cx| cx.new(|_| RowTooltip(label.clone())).into())
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            let _ = event;
            action(window, cx);
        })
        .child(icon(glyph).size(14.0))
}

/// Hover-card body: workspace title, display directory path, absolute creation time.
pub fn workspace_hover_content(
    label: &str,
    cwd: Option<&str>,
    created_at: i64,
    copy: WorkspaceCopy,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(p.alias_hovercard_label_primary)
                .child(label.to_owned()),
        )
        .children(cwd.map(|cwd| {
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(p.alias_hovercard_label_secondary)
                .child(cwd.to_owned())
        }))
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(p.alias_hovercard_label_secondary)
                .child(created_label(created_at, copy)),
        )
}

/// Hover-card body: full title, display working directory, relative time,
/// optional scheduled-task seat, every relevant live status, and archive state.
pub fn session_hover_content(
    node: &SessionNode,
    cwd: Option<&str>,
    now: u64,
    slots: &RowSlotFactories,
    copy: WorkspaceCopy,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let statuses = hover_card_statuses(node, copy);
    let mut content = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(p.alias_hovercard_label_primary)
                .child(display_title(node, copy)),
        )
        .children(cwd.map(|cwd| {
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(p.alias_hovercard_label_secondary)
                .child(cwd.to_owned())
        }));
    if !node.blank {
        content = content.child(
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(p.alias_hovercard_label_secondary)
                .child(hover_time_label(node.updated_at, now, copy)),
        );
    }
    if let Some(factory) = &slots.hover {
        content = content.child(factory(&node.id));
    }
    for status in statuses {
        content = content.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(12.0))
                .line_height(px(20.0))
                .text_color(p.alias_hovercard_label_tertiary)
                .child(state_dot(status.state, cx))
                .child(status.label),
        );
    }
    if node.archived {
        content = content.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(12.0))
                .line_height(px(20.0))
                .text_color(p.alias_hovercard_label_tertiary)
                .child(icon("archive-outline").size(14.0))
                .child(copy.t("row.archived")),
        );
    }
    content
}

fn project_label(props: &ProjectRowProps) -> String {
    if props.group.workspace_id.is_none() {
        props.copy.t("group.ungrouped").to_string()
    } else {
        props.group.label.clone()
    }
}

/// Native GPUI Workspace/Ungrouped header row. The ungrouped bucket is produced
/// by the same renderer with no create/reorder/menu actions, matching
/// `ProjectRowItem`'s split in the React source.
pub fn project_row_item(props: ProjectRowProps, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    let row = props.group.clone();
    let label = project_label(&props);
    let active = props.contains_current_descendant || (row.expanded && row.contains_current);
    let workspace_target = match (row.workspace_id.clone(), row.cwd.clone()) {
        (Some(workspace_id), Some(path)) => Some(RowMenuTarget::Workspace {
            workspace_id,
            path,
            display_title: label.clone(),
        }),
        _ => None,
    };
    let key = row.key.clone();
    let on_toggle = props.on_toggle.clone();
    let hover_bg = p.alias_interactive_bg_hover;
    let group_name = "workspace-project-row";
    let mut root = div()
        .id(SharedString::from(format!("workspace:{key}")))
        .group(group_name)
        .relative()
        .flex()
        .flex_none()
        .w_full()
        .h(px(32.0))
        .items_center()
        .min_w_0()
        .rounded(px(radius::MD))
        .cursor_pointer()
        .pl(px(8.0))
        .pr(px(8.0))
        .gap(px(8.0))
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(p.alias_label_primary)
        .hover(move |style| style.bg(hover_bg))
        .when(props.menu_open, |style| {
            style.bg(p.alias_interactive_bg_hover)
        })
        .on_click(move |_, window, cx| on_toggle(window, cx));

    root = root.child(
        slot()
            .relative()
            .text_color(if active {
                p.alias_state_business_primary
            } else {
                p.alias_label_tertiary
            })
            .child(
                div()
                    .group_hover(group_name, |style| style.hidden())
                    .child(icon(if row.expanded {
                        "folder-open"
                    } else {
                        "folder-close"
                    })),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .hidden()
                    .text_color(p.alias_label_caption)
                    .group_hover(group_name, |mut style| {
                        style.visibility = Some(Visibility::Visible);
                        style
                    })
                    .child(
                        svg()
                            .path(icon_asset_path("triangle-right-fill", IconWeight::Regular))
                            .size(px(16.0))
                            .with_transformation(Transformation::rotate(radians(
                                if row.expanded { 90.0 } else { 0.0 },
                            ))),
                    ),
            ),
    );
    root = root.child(truncated(label.clone()).flex_1());

    let mut actions = div()
        .flex_none()
        .h(px(20.0))
        .items_center()
        .gap(px(12.0))
        .when(props.hover_available && !props.menu_open, |actions| {
            actions.hidden().group_hover(group_name, |mut style| {
                style.visibility = Some(Visibility::Visible);
                style
            })
        });
    if let (Some(factory), Some(target)) = (&props.slots.context_menu_button, workspace_target) {
        actions = actions.child(factory(
            target,
            props
                .copy
                .t_with("actions.workspace.aria", &[("name", label.as_str())]),
        ));
    }
    if props.can_create && row.workspace_id.is_some() {
        let workspace_id = row.workspace_id.clone().unwrap_or_default();
        let create = props.on_create.clone();
        let aria = props
            .copy
            .t_with("actions.newSession.aria", &[("name", label.as_str())]);
        actions = actions.child(
            icon_action(
                SharedString::from(format!("workspace-new-session:{key}")),
                "new-chat-outline",
                props.copy.t("actions.newSession"),
                Rc::new(move |window, cx| create(workspace_id.clone(), window, cx)),
                cx,
            )
            .child(div().hidden().child(aria)),
        );
    }
    root.child(actions)
}

/// One flat search result: title, Workspace context, and optional content excerpt.
pub fn search_result_item(props: SearchResultRowProps, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    let result = props.result.clone();
    let selected = Some(result.id.as_str()) == props.current_id.as_deref();
    let statuses = session_statuses((&result).into(), props.copy);
    let primary = statuses[0].clone();
    let title = if result.title.is_empty() {
        props.copy.t("session.untitled").to_string()
    } else {
        result.title.clone()
    };
    let workspace = if result.workspace.is_empty() {
        props.copy.t("group.ungrouped").to_string()
    } else {
        result.workspace.clone()
    };
    let on_open = props.on_open.clone();
    let id = result.id.clone();
    let hover_bg = p.alias_interactive_bg_hover;
    let group = "workspace-search-result-row";
    let mut heading = div()
        .flex()
        .items_center()
        .min_w_0()
        .child(
            slot().children(
                (!result.archived && primary.state != StateDotState::Idle)
                    .then(|| status_dots(&statuses, cx)),
            ),
        )
        .child(
            truncated(title)
                .mx(px(8.0))
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(if result.archived {
                    p.alias_label_caption
                } else {
                    p.alias_label_primary
                }),
        );
    if result.archived && props.can_unarchive {
        let unarchive = props.on_unarchive.clone();
        let unarchive_id = result.id.clone();
        heading = heading.child(div().ml_auto().child(icon_action(
            SharedString::from(format!("unarchive:{}", result.id)),
            "unarchive-outline",
            props.copy.t("menu.unarchiveSession"),
            Rc::new(move |window, cx| unarchive(unarchive_id.clone(), window, cx)),
            cx,
        )));
    }
    let mut meta = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .min_w_0()
        .ml(px(24.0))
        .child(
            truncated(workspace)
                .flex_none()
                .max_w(gpui::relative(if result.snippet.is_some() {
                    0.4
                } else {
                    1.0
                }))
                .text_size(px(12.0))
                .line_height(px(17.0))
                .text_color(if result.archived {
                    p.alias_label_caption
                } else {
                    p.alias_label_tertiary
                }),
        );
    if let Some(snippet) = result.snippet.clone() {
        meta = meta.child(
            truncated(snippet)
                .flex_1()
                .min_w_0()
                .text_size(px(12.0))
                .line_height(px(17.0))
                .text_color(if result.archived {
                    p.alias_label_caption
                } else {
                    p.alias_label_secondary
                }),
        );
    }
    div()
        .id(SharedString::from(format!("search:{}", result.id)))
        .group(group)
        .flex()
        .flex_col()
        .w_full()
        .min_h(px(48.0))
        .rounded(px(radius::LG))
        .px(px(8.0))
        .py(px(4.0))
        .cursor_pointer()
        .text_color(p.alias_label_primary)
        .hover(move |style| style.bg(hover_bg))
        .when(selected, |style| style.bg(p.alias_interactive_bg_hover))
        .on_click(move |_, window, cx| on_open(id.clone(), window, cx))
        .child(heading)
        .child(meta)
}

fn drop_marker(half: DropHalf, cx: &App) -> Div {
    let color = cx.theme().palette.alias_state_business_primary;
    div()
        .absolute()
        .left(px(0.0))
        .right(px(4.0))
        .h(px(2.0))
        .when(half == DropHalf::Before, |line| line.top(px(-7.0)))
        .when(half == DropHalf::After, |line| line.bottom(px(-7.0)))
        .bg(color)
}

/// One top-level 32px session row.
pub fn session_node_item(props: SessionRowProps, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    let node = props.node.clone();
    let title = display_title(&node, props.copy);
    let selected = Some(node.id.as_str()) == props.current_id.as_deref();
    let statuses = session_statuses((&node).into(), props.copy);
    let primary = statuses[0].clone();
    let show_status = primary.state != StateDotState::Idle;
    let trailing_text = primary
        .trailing_label
        .clone()
        .unwrap_or_else(|| time_label(node.updated_at, props.now, props.copy));
    let on_open = props.on_open.clone();
    let open_id = node.id.clone();
    let hover_bg = p.alias_interactive_bg_hover;
    let group = "workspace-session-row";
    let mut root = div()
        .id(SharedString::from(format!("session:{}", node.id)))
        .group(group)
        .relative()
        .flex()
        .flex_none()
        .w_full()
        .h(px(32.0))
        .items_center()
        .min_w_0()
        .rounded(px(radius::MD))
        .cursor_pointer()
        .pl(px(8.0))
        .pr(px(8.0))
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(p.alias_label_primary)
        .hover(move |style| style.bg(hover_bg))
        .when(selected || props.menu_open, |style| {
            style.bg(p.alias_interactive_bg_hover)
        })
        .on_click(move |_, window, cx| on_open(open_id.clone(), window, cx))
        .tab_index(0)
        .focus_ring(cx)
        .on_key_down({
            let on_open = props.on_open.clone();
            let id = node.id.clone();
            move |event, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    on_open(id.clone(), window, cx);
                }
            }
        });

    if let Some(marker) = props.drag.as_ref().and_then(|drag| drag.marker) {
        root = root.child(drop_marker(marker, cx));
    }

    let leading = slot().children((!node.archived && !node.blank).then(|| {
        if show_status {
            status_dots(&statuses, cx)
        } else if let Some(factory) = &props.slots.leading {
            factory(&node.id)
        } else {
            div().into_any_element()
        }
    }));
    root = root.child(leading);

    let rename = props.on_rename_request.clone();
    let rename_id = node.id.clone();
    let stored_title = node.title.clone();
    let renamable = props.can_rename && !node.blank;
    let title_element = truncated(title.clone())
        .id(SharedString::from(format!("session-title:{}", node.id)))
        .flex_1()
        .mr(px(12.0))
        .ml(px(8.0))
        .text_color(if node.archived {
            p.alias_label_caption
        } else {
            p.alias_label_primary
        })
        .on_click(move |event, window, cx| {
            if !renamable {
                return;
            }
            let count = match event {
                gpui::ClickEvent::Mouse(mouse) => mouse.down.click_count,
                _ => 0,
            };
            if count > 1 {
                cx.stop_propagation();
                rename(rename_id.clone(), stored_title.clone(), window, cx);
            }
        });
    root = root.child(title_element);

    if !node.blank {
        let resting_visible =
            !(props.hover_available || props.menu_open || props.input_modality_keyboard);
        let mut resting = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_color(p.alias_label_tertiary)
            .when(!resting_visible, |resting| {
                resting.group_hover(group, |style| style.hidden())
            })
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .line_height(px(16.0))
                    .child(trailing_text),
            );
        if let Some(factory) = &props.slots.trailing {
            resting = resting.child(factory(&node.id));
        }
        if node.pinned && !node.archived {
            resting = resting.child(pinned_indicator(&node.id, props.copy, cx));
        }
        root = root.child(resting);

        let mut actions = div()
            .id(SharedString::from(format!("session-actions:{}", node.id)))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            .ml(px(1.0))
            .when(props.hover_available && !props.menu_open, |actions| {
                actions.hidden().group_hover(group, |mut style| {
                    style.visibility = Some(Visibility::Visible);
                    style
                })
            })
            .on_click(|_, _, cx| cx.stop_propagation());
        let display = title.clone();
        if let Some(factory) = &props.slots.context_menu_button {
            actions = actions.child(factory(
                RowMenuTarget::Session {
                    session_id: node.id.clone(),
                    display_title: node.title.clone(),
                },
                props
                    .copy
                    .t_with("actions.session.aria", &[("name", display.as_str())]),
            ));
        }
        if let Some(factory) = &props.slots.quick_actions {
            actions = actions.child(factory(&node.id, &node.title));
        }
        root = root.child(actions);
    }
    root
}

/// Re-export the MIME constant beside the adapter for native drag integration.
pub const SESSION_DRAG_MIME: &str = SESSION_DRAG_TYPE;
