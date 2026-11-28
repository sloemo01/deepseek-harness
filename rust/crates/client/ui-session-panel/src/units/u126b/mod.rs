//! Migration unit `u126b` for `packages/client/ui-session-panel`.
//!
//! Native session-panel behavior and GPUI presentation: persisted docking
//! preference, at-most-one overlay, probe-driven dockability, exact section
//! ordering/reordering semantics, project path presentation, fold/details
//! factories, localized copy, and the panel/toggle visual structure.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, AnyElement, App, Window, div, px};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, FocusRing, Locale, icon};

pub const ENVIRONMENT_SECTION_ID: &str = "environment";
pub const SECTION_ORDER_STORAGE_KEY: &str = "dsh.sessionPanel.sectionOrder";
pub const PINNED_STORAGE_KEY: &str = "dsh.sessionPanel.pinned";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionPanelSectionEntry {
    pub id: String,
    pub label: String,
    pub order: i32,
}

/// Project registrations in display order. Unlabeled entries are reported and omitted.
pub fn project_sections(
    entries: impl IntoIterator<Item = (String, Option<String>, Option<i32>, Option<String>)>,
    mut report: impl FnMut(String),
) -> Vec<SessionPanelSectionEntry> {
    let mut rows = Vec::new();
    for (id, label, order, registrant) in entries {
        let label = label.unwrap_or_default();
        if label.is_empty() {
            report(format!(
                "ui-session-panel: section \"{id}\" from {} has no label and is not shown",
                registrant.as_deref().unwrap_or("an unknown registrant")
            ));
            continue;
        }
        rows.push(SessionPanelSectionEntry {
            id,
            label,
            order: order.unwrap_or(0),
        });
    }
    rows.sort_by_key(|row| row.order);
    rows
}

/// Put sections in the reader's chosen order after immovable Environment.
/// Unknown preferred ids are ignored; new sections follow the same predecessor
/// they had in registered order, or lead when none precedes them there.
pub fn order_sections(
    sections: &[SessionPanelSectionEntry],
    preferred: &[String],
) -> Vec<SessionPanelSectionEntry> {
    let environment = sections
        .iter()
        .find(|section| section.id == ENVIRONMENT_SECTION_ID)
        .cloned();
    let rest = sections
        .iter()
        .filter(|section| section.id != ENVIRONMENT_SECTION_ID)
        .cloned()
        .collect::<Vec<_>>();
    let by_id = rest
        .iter()
        .map(|section| (section.id.clone(), section.clone()))
        .collect::<HashMap<_, _>>();
    let mut seen = HashSet::new();
    let mut ordered = preferred
        .iter()
        .filter(|id| seen.insert((*id).clone()))
        .filter_map(|id| by_id.get(id).cloned())
        .collect::<Vec<_>>();
    if ordered.is_empty() {
        let mut out = Vec::new();
        if let Some(environment) = environment {
            out.push(environment);
        }
        out.extend(rest);
        return out;
    }
    let named = ordered
        .iter()
        .map(|section| section.id.clone())
        .collect::<HashSet<_>>();
    let mut anchor: Option<String> = None;
    for section in rest {
        if !named.contains(&section.id) {
            let position = anchor
                .as_ref()
                .and_then(|anchor| ordered.iter().position(|row| &row.id == anchor))
                .map_or(0, |index| index + 1);
            ordered.insert(position, section.clone());
        }
        anchor = Some(section.id);
    }
    let mut out = Vec::new();
    if let Some(environment) = environment {
        out.push(environment);
    }
    out.extend(ordered);
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionPanelVisibility {
    pub pinned: bool,
    pub overlay: Option<&'static str>,
}

/// Owned visibility snapshot; session ids are ordinary owned strings in Rust.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VisibilitySnapshot {
    pub pinned: bool,
    pub overlay: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionPanelPresentation {
    Docked,
    Overlay,
    Hidden,
}

/// Decide how one session's panel shows.
pub fn presentation_of(
    fits: bool,
    visibility: &VisibilitySnapshot,
    session_id: &str,
) -> SessionPanelPresentation {
    if fits {
        return if visibility.pinned {
            SessionPanelPresentation::Docked
        } else {
            SessionPanelPresentation::Hidden
        };
    }
    if visibility.overlay.as_deref() == Some(session_id) {
        SessionPanelPresentation::Overlay
    } else {
        SessionPanelPresentation::Hidden
    }
}

/// Shared visibility, at-most-one overlay, and probe-derived dockability.
/// Native hosts report probe widths through `set_probe_width`; the width's
/// 1px threshold exactly matches the browser CSS contract.
pub struct SessionPanelState {
    pinned: bool,
    overlay: Option<String>,
    probes: HashMap<String, bool>,
    owners: HashMap<String, String>,
    dockable: HashMap<String, bool>,
    revision: u64,
}

impl Default for SessionPanelState {
    fn default() -> Self {
        Self {
            pinned: true,
            overlay: None,
            probes: HashMap::new(),
            owners: HashMap::new(),
            dockable: HashMap::new(),
            revision: 0,
        }
    }
}

impl SessionPanelState {
    pub fn visibility(&self) -> VisibilitySnapshot {
        VisibilitySnapshot {
            pinned: self.pinned,
            overlay: self.overlay.clone(),
        }
    }

    pub fn dockable(&self) -> &HashMap<String, bool> {
        &self.dockable
    }

    pub fn probes(&self) -> &HashMap<String, bool> {
        &self.probes
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Persisted docking preference; any value other than explicit false keeps default true.
    pub fn restore_pinned(&mut self, stored_false: bool) {
        self.pinned = !stored_false;
        self.revision += 1;
    }

    pub fn attach_probe(&mut self, session_id: &str, probe: &str) {
        self.owners.insert(probe.to_owned(), session_id.to_owned());
        self.probes.insert(probe.to_owned(), false);
        self.recompute_room(session_id);
    }

    pub fn set_probe_width(&mut self, probe: &str, width: f32) {
        if !self.owners.contains_key(probe) {
            return;
        }
        self.probes.insert(probe.to_owned(), width >= 1.0);
        let session = self.owners[probe].clone();
        self.recompute_room(&session);
    }

    pub fn detach_probe(&mut self, probe: &str) {
        let Some(session) = self.owners.remove(probe) else {
            return;
        };
        self.probes.remove(probe);
        self.recompute_room(&session);
    }

    /// Toggle from a session header. No effect while no chat view shows it.
    pub fn toggle(&mut self, session_id: &str) {
        let Some(dockable) = self.dockable.get(session_id).copied() else {
            return;
        };
        if dockable {
            self.pinned = !self.pinned;
            self.set_overlay(None);
        } else {
            let close = self.overlay.as_deref() == Some(session_id);
            self.set_overlay((!close).then(|| session_id.to_owned()));
        }
        self.revision += 1;
    }

    pub fn close_overlay(&mut self, session_id: &str) {
        if self.overlay.as_deref() == Some(session_id) {
            self.set_overlay(None);
            self.revision += 1;
        }
    }

    fn set_overlay(&mut self, overlay: Option<String>) {
        self.overlay = overlay;
        self.enforce_overlay_room();
    }

    fn recompute_room(&mut self, session_id: &str) {
        let mut any = None;
        for (probe, owner) in &self.owners {
            if owner == session_id {
                let fits = self.probes.get(probe).copied().unwrap_or(false);
                any = Some(any.unwrap_or(false) || fits);
            }
        }
        match any {
            Some(value) => {
                self.dockable.insert(session_id.to_owned(), value);
            }
            None => {
                self.dockable.remove(session_id);
            }
        }
        self.enforce_overlay_room();
        self.revision += 1;
    }

    fn enforce_overlay_room(&mut self) {
        let Some(session) = self.overlay.clone() else {
            return;
        };
        if self.dockable.get(&session).copied() != Some(false) {
            self.overlay = None;
        }
    }
}

/// Move one section beside another and return the complete live order to persist.
pub fn moved_order(
    sections: &[SessionPanelSectionEntry],
    id: &str,
    target: &str,
    placement: &str,
) -> Option<Vec<String>> {
    if id == target || id == ENVIRONMENT_SECTION_ID {
        return None;
    }
    if !sections.iter().any(|section| section.id == id)
        || !sections.iter().any(|section| section.id == target)
    {
        return None;
    }
    let moving = sections.iter().find(|section| section.id == id)?.clone();
    let mut rest = sections
        .iter()
        .filter(|section| section.id != id && section.id != ENVIRONMENT_SECTION_ID)
        .cloned()
        .collect::<Vec<_>>();
    let mut index = rest.iter().position(|section| section.id == target)?;
    if placement == "after" || target == ENVIRONMENT_SECTION_ID {
        index += 1;
    }
    rest.insert(index.min(rest.len()), moving);
    let mut ids = Vec::new();
    if sections
        .iter()
        .any(|section| section.id == ENVIRONMENT_SECTION_ID)
    {
        ids.push(ENVIRONMENT_SECTION_ID.to_owned());
    }
    ids.extend(rest.into_iter().map(|section| section.id));
    Some(ids)
}

/// Abbreviate a host-home prefix as `~`, preserving roots and Windows separators.
pub fn abbreviate_home_path(path: &str, home: Option<&str>) -> String {
    let Some(home) = home.filter(|home| !home.is_empty()) else {
        return path.to_owned();
    };
    if path == home {
        return "~".to_owned();
    }
    for separator in ["/", "\\"] {
        let prefix = format!("{home}{separator}");
        if let Some(rest) = path.strip_prefix(&prefix) {
            return format!("~{separator}{rest}");
        }
    }
    path.to_owned()
}

/// Split a display path into parent directory and final name.
pub fn path_parts(path: &str) -> (String, String) {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return (path.to_owned(), path.to_owned());
    }
    match trimmed.rfind(['/', '\\']) {
        Some(index) => (
            trimmed[..=index].to_owned(),
            trimmed[index + 1..].to_owned(),
        ),
        None => (String::new(), trimmed.to_owned()),
    }
}

/// Locale-owned copy.
#[derive(Clone, Copy, Debug)]
pub struct SessionPanelCopy {
    pub panel_name: &'static str,
    pub toggle_show: &'static str,
    pub toggle_hide: &'static str,
    pub toggle_unavailable: &'static str,
    pub section_environment: &'static str,
    pub project_label: &'static str,
    pub project_actions: &'static str,
}

pub const fn copy_for_locale(locale: Locale) -> SessionPanelCopy {
    match locale {
        Locale::Zh => SessionPanelCopy {
            panel_name: "会话面板",
            toggle_show: "显示会话面板",
            toggle_hide: "隐藏会话面板",
            toggle_unavailable: "切换到「对话」视图后可显示会话面板",
            section_environment: "环境",
            project_label: "工作目录",
            project_actions: "工作目录操作",
        },
        Locale::En => SessionPanelCopy {
            panel_name: "Session panel",
            toggle_show: "Show session panel",
            toggle_hide: "Hide session panel",
            toggle_unavailable: "Switch to the Chat view to show the session panel",
            section_environment: "Environment",
            project_label: "Working folder",
            project_actions: "Working folder actions",
        },
        Locale::Ja => SessionPanelCopy {
            panel_name: "セッションパネル",
            toggle_show: "セッションパネルを表示",
            toggle_hide: "セッションパネルを非表示",
            toggle_unavailable: "「チャット」ビューに切り替えるとセッションパネルを表示できます",
            section_environment: "環境",
            project_label: "作業フォルダー",
            project_actions: "作業フォルダーの操作",
        },
        Locale::Es => SessionPanelCopy {
            panel_name: "Panel de la sesión",
            toggle_show: "Mostrar el panel de la sesión",
            toggle_hide: "Ocultar el panel de la sesión",
            toggle_unavailable: "Cambia a la vista Chat para mostrar el panel de la sesión",
            section_environment: "Entorno",
            project_label: "Carpeta de trabajo",
            project_actions: "Acciones de la carpeta de trabajo",
        },
        Locale::Fr => SessionPanelCopy {
            panel_name: "Panneau de session",
            toggle_show: "Afficher le panneau de session",
            toggle_hide: "Masquer le panneau de session",
            toggle_unavailable: "Passez à la vue Discussion pour afficher le panneau de session",
            section_environment: "Environnement",
            project_label: "Dossier de travail",
            project_actions: "Actions sur le dossier de travail",
        },
        Locale::De => SessionPanelCopy {
            panel_name: "Sitzungsbereich",
            toggle_show: "Sitzungsbereich anzeigen",
            toggle_hide: "Sitzungsbereich ausblenden",
            toggle_unavailable: "Wechseln Sie zur Ansicht „Chat“, um den Sitzungsbereich anzuzeigen",
            section_environment: "Umgebung",
            project_label: "Arbeitsordner",
            project_actions: "Aktionen für den Arbeitsordner",
        },
        Locale::Ru => SessionPanelCopy {
            panel_name: "Панель сеанса",
            toggle_show: "Показать панель сеанса",
            toggle_hide: "Скрыть панель сеанса",
            toggle_unavailable: "Переключитесь на вид «Чат», чтобы показать панель сеанса",
            section_environment: "Среда",
            project_label: "Рабочая папка",
            project_actions: "Действия с рабочей папкой",
        },
        Locale::Pt => SessionPanelCopy {
            panel_name: "Painel da sessão",
            toggle_show: "Mostrar painel da sessão",
            toggle_hide: "Ocultar painel da sessão",
            toggle_unavailable: "Mude para a visualização Chat para mostrar o painel da sessão",
            section_environment: "Ambiente",
            project_label: "Pasta de trabalho",
            project_actions: "Ações da pasta de trabalho",
        },
    }
}

pub fn panel_element_id(session_id: &str) -> String {
    format!("session-panel-{session_id}")
}

pub fn toggle_element_id(session_id: &str) -> String {
    format!("session-panel-toggle-{session_id}")
}

/// Details kinds and labels shown on the dark hover surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelDetailsFact {
    pub kind: String,
    pub label: String,
}

pub fn panel_details(
    title: Option<String>,
    lines: Vec<String>,
    status: Option<(String, String)>,
    facts: Vec<PanelDetailsFact>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut root = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(10.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_hovercard_label_primary)
        .bg(p.alias_hovercard_bg);
    if let Some(title) = title {
        root = root.child(div().font_weight(gpui::FontWeight::MEDIUM).child(title));
    }
    for line in lines {
        root = root.child(div().opacity(0.82).child(line));
    }
    if let Some((state, label)) = status {
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .size(px(8.0))
                        .rounded_full()
                        .bg(p.alias_state_warn_primary),
                )
                .child(format!("{state} {label}")),
        );
    }
    if !facts.is_empty() {
        root = root.child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(10.0))
                .children(facts.into_iter().map(|fact| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(icon(fact_icon(&fact.kind)).size(14.0))
                        .child(fact.label)
                        .into_any_element()
                })),
        );
    }
    root.into_any_element()
}

fn fact_icon(kind: &str) -> &'static str {
    match kind {
        "turns" => "chat-outline",
        "tokens" => "token-outline",
        "cost" => "cost-outline",
        "time" => "clock-outline",
        _ => "info-outline",
    }
}

/// Fold row factory: chevron down while rows are held back and up when expanded.
pub fn panel_fold(
    expanded: bool,
    label: String,
    name: String,
    on_toggle: Rc<dyn Fn(&mut Window, &mut App)>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .id("session-panel-fold")
        .flex()
        .items_center()
        .gap(px(8.0))
        .h(px(32.0))
        .px(px(10.0))
        .rounded(px(radius::SM))
        .cursor_pointer()
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
        .tooltip(move |_, cx| {
            let name = name.clone();
            cx.new(|_| PanelTooltip(name)).into()
        })
        .on_click(move |_, window, cx| on_toggle(window, cx))
        .child(
            icon(if expanded {
                "chevron-up-outline"
            } else {
                "chevron-down-outline"
            })
            .size(14.0)
            .color(p.alias_label_tertiary),
        )
        .child(
            div()
                .text_color(p.alias_label_secondary)
                .text_size(px(13.0))
                .child(label),
        )
        .into_any_element()
}

struct PanelTooltip(String);
impl Render for PanelTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(radius::SM))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(12.0))
            .child(self.0.clone())
    }
}

/// Environment working-folder row. `home` abbreviates the displayed path only;
/// context/menu actions always receive the original full path.
pub fn project_row(
    path: &str,
    home: Option<&str>,
    _copy: SessionPanelCopy,
    open_menu: Rc<dyn Fn(&mut Window, &mut App)>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let shown = abbreviate_home_path(path, home);
    let (directory, name) = path_parts(&shown);
    let parent = if directory == "/" || directory == "\\" || directory.chars().nth(1) == Some(':') {
        directory
    } else {
        directory.trim_end_matches(['/', '\\']).to_owned()
    };
    div()
        .id("session-panel-project")
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_h(px(36.0))
        .px(px(10.0))
        .rounded(px(radius::SM))
        .cursor_pointer()
        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
        .on_click(move |_, window, cx| open_menu(window, cx))
        .child(
            icon("folder-close")
                .size(16.0)
                .color(p.alias_label_secondary),
        )
        .child(
            div()
                .flex()
                .min_w_0()
                .flex_1()
                .items_baseline()
                .gap(px(4.0))
                .child(
                    div()
                        .text_color(p.alias_label_primary)
                        .text_size(px(13.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(name),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(p.alias_label_tertiary)
                        .text_size(px(12.0))
                        .child(parent),
                ),
        )
        .child(
            icon("more-outline")
                .size(16.0)
                .color(p.alias_label_tertiary),
        )
        .into_any_element()
}

/// Header toggle. The unavailable state is distinctly rendered rather than
/// hidden because the panel has no place to show outside a chat view.
pub fn session_panel_toggle(
    available: bool,
    open: bool,
    copy: SessionPanelCopy,
    indicators: Option<AnyElement>,
    toggle: Rc<dyn Fn(&mut Window, &mut App)>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let label = if available {
        if open {
            copy.toggle_hide
        } else {
            copy.toggle_show
        }
    } else {
        copy.toggle_unavailable
    };
    let mut row = div()
        .id("session-panel-toggle")
        .flex()
        .items_center()
        .gap(px(5.0))
        .h(px(28.0))
        .px(px(6.0))
        .rounded(px(radius::SM))
        .text_color(if available {
            p.alias_label_secondary
        } else {
            p.alias_label_dimmed
        })
        .text_size(px(13.0))
        .tooltip(move |_, cx| {
            let label = label.to_owned();
            cx.new(|_| PanelTooltip(label)).into()
        })
        .child(icon("flat-list-outline").size(16.0))
        .child(copy.panel_name);
    if let Some(indicators) = indicators {
        row = row.child(indicators);
    }
    if available {
        row = row
            .cursor_pointer()
            .focusable()
            .tab_index(0)
            .focus_ring(cx)
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .on_click(move |_, window, cx| toggle(window, cx));
    } else {
        row = row.cursor_default().opacity(0.55);
    }
    row.into_any_element()
}

/// Panel chrome: section titles and supplied native bodies. The `probe` element
/// remains even when hidden, preserving the dockability measurement contract.
pub fn session_panel(
    presentation: SessionPanelPresentation,
    sections: Vec<(SessionPanelSectionEntry, Option<AnyElement>)>,
    probe_width_fits: bool,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let probe = div()
        .id("session-panel-dock-probe")
        .w(px(if probe_width_fits { 1.0 } else { 0.0 }))
        .h(px(1.0));
    if presentation == SessionPanelPresentation::Hidden {
        return probe.into_any_element();
    }
    let mut body = div().flex().flex_col().min_h_0();
    for (section, content) in sections {
        if let Some(content) = content {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(32.0))
                            .px(px(10.0))
                            .text_color(p.alias_label_tertiary)
                            .text_size(px(12.0))
                            .child(section.label)
                            .children((section.id != ENVIRONMENT_SECTION_ID).then(|| {
                                icon("drag-handle-outline").size(14.0).into_any_element()
                            })),
                    )
                    .child(content),
            );
        }
    }
    div()
        .flex()
        .child(probe)
        .child(
            div()
                .flex()
                .flex_col()
                .w(px(280.0))
                .max_h_full()
                .overflow_hidden()
                .rounded(px(radius::LG))
                .border(px(1.0))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_layer_2)
                .when(
                    presentation == SessionPanelPresentation::Overlay,
                    |element| element.shadow(cx.theme().elevation_prominent(p.alias_border_l1)),
                )
                .child(body),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, order: i32) -> SessionPanelSectionEntry {
        SessionPanelSectionEntry {
            id: id.into(),
            label: id.into(),
            order,
        }
    }

    #[test]
    fn environment_leads_and_new_sections_follow_registered_anchor() {
        let sections = vec![row("environment", 0), row("a", 1), row("b", 2), row("c", 3)];
        let ordered = order_sections(&sections, &["c".into(), "a".into()]);
        assert_eq!(
            ordered
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            vec!["environment", "c", "a", "b"]
        );
    }

    #[test]
    fn overlay_closes_when_room_appears() {
        let mut state = SessionPanelState::default();
        state.attach_probe("s", "p");
        state.toggle("s");
        assert_eq!(state.visibility().overlay.as_deref(), Some("s"));
        state.set_probe_width("p", 1.0);
        assert_eq!(state.visibility().overlay, None);
    }

    #[test]
    fn home_paths_and_parts() {
        assert_eq!(abbreviate_home_path("/home/u/a", Some("/home/u")), "~/a");
        assert_eq!(path_parts("~/a/b"), ("~/a/".into(), "b".into()));
    }
}
