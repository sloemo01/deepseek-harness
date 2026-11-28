//! Right-sidebar layout store model ported from the TypeScript oracle.

use std::collections::{BTreeMap, BTreeSet};

use dsh_ui_prelude::serde::{Deserialize, Serialize};

pub const SIDEBAR_RIGHT_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-right";
pub const PERSISTENCE_KEY: &str = "dsh.sidebar-right.v1";
pub const DEFAULT_WIDTH: f32 = 320.0;
pub const MIN_WIDTH: f32 = 240.0;
pub const MAX_WIDTH: f32 = 800.0;
pub const MAX_FLOATING_WIDTH: f32 = 960.0;
pub const MAX_FLOATING_HEIGHT: f32 = 720.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SidebarSurface {
    Sidebar,
    Dock,
    Floating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SidebarPaneKind {
    Primary,
    Secondary,
    Floating,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarTabState {
    pub id: String,
    pub occurrence: u64,
    pub page: String,
    pub resource: Option<String>,
    pub content_key: Option<String>,
    pub title: Option<String>,
    pub dirty: bool,
    pub guide: bool,
}

impl SidebarTabState {
    pub fn new(id: impl Into<String>, page: impl Into<String>, resource: Option<String>) -> Self {
        Self {
            id: id.into(),
            occurrence: 1,
            page: page.into(),
            resource,
            content_key: None,
            title: None,
            dirty: false,
            guide: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarPaneState {
    pub id: String,
    pub kind: SidebarPaneKind,
    pub tabs: Vec<SidebarTabState>,
    pub active: Option<String>,
    pub width: f32,
    pub height: Option<f32>,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub z: u32,
    pub minimized: bool,
}

impl SidebarPaneState {
    pub fn new(id: impl Into<String>, kind: SidebarPaneKind) -> Self {
        Self {
            id: id.into(),
            kind,
            tabs: Vec::new(),
            active: None,
            width: DEFAULT_WIDTH,
            height: None,
            x: None,
            y: None,
            z: 0,
            minimized: false,
        }
    }

    pub fn tab_mut(&mut self, key: &str) -> Option<&mut SidebarTabState> {
        self.tabs.iter_mut().find(|tab| occurrence_key(tab) == key)
    }
}

pub fn occurrence_key(tab: &SidebarTabState) -> String {
    format!("{}#{}", tab.id, tab.occurrence)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarRightLayout {
    pub expanded: bool,
    /// Whether the drawn panel fills the viewport while retaining its track.
    #[serde(default)]
    pub fullscreen: bool,
    pub width: f32,
    pub primary: SidebarPaneState,
    pub secondary: Option<SidebarPaneState>,
    pub floating: BTreeMap<String, SidebarPaneState>,
    pub active_surface: SidebarSurface,
    pub revision: u64,
}

impl Default for SidebarRightLayout {
    fn default() -> Self {
        Self {
            expanded: true,
            fullscreen: false,
            width: DEFAULT_WIDTH,
            primary: SidebarPaneState::new("primary", SidebarPaneKind::Primary),
            secondary: None,
            floating: BTreeMap::new(),
            active_surface: SidebarSurface::Sidebar,
            revision: 0,
        }
    }
}

/// A resource/content identity used for occurrence matching. Page stays in the
/// visual tab id; content keys isolate otherwise identical resources.
pub fn tab_identity(id: &str, resource: Option<&str>, content_key: Option<&str>) -> String {
    format!(
        "{id}|{}|{}",
        resource.unwrap_or(""),
        content_key.unwrap_or("")
    )
}

pub fn same_identity(
    a: &SidebarTabState,
    id: &str,
    resource: Option<&str>,
    content_key: Option<&str>,
) -> bool {
    tab_identity(&a.id, a.resource.as_deref(), a.content_key.as_deref())
        == tab_identity(id, resource, content_key)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarRightSessionState {
    pub by_session: BTreeMap<String, SidebarRightLayout>,
}

/// Immutable snapshot describing where an occurrence lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabLocation {
    pub pane: String,
    pub surface: SidebarSurface,
    pub occurrence: u64,
}

pub fn locate_tab(
    layout: &SidebarRightLayout,
    id: &str,
    occurrence: Option<u64>,
) -> Option<TabLocation> {
    let scan = |pane: &SidebarPaneState, surface: SidebarSurface| {
        pane.tabs
            .iter()
            .find(|tab| tab.id == id && occurrence.is_none_or(|n| tab.occurrence == n))
            .map(|tab| TabLocation {
                pane: pane.id.clone(),
                surface,
                occurrence: tab.occurrence,
            })
    };
    scan(&layout.primary, SidebarSurface::Sidebar)
        .or_else(|| {
            layout
                .secondary
                .as_ref()
                .and_then(|pane| scan(pane, SidebarSurface::Dock))
        })
        .or_else(|| {
            layout
                .floating
                .values()
                .find_map(|pane| scan(pane, SidebarSurface::Floating))
        })
}

fn pane_mut<'a>(layout: &'a mut SidebarRightLayout, id: &str) -> Option<&'a mut SidebarPaneState> {
    if layout.primary.id == id {
        return Some(&mut layout.primary);
    }
    if layout.secondary.as_ref().is_some_and(|pane| pane.id == id) {
        return layout.secondary.as_mut();
    }
    layout.floating.get_mut(id)
}

fn active_key(pane: &SidebarPaneState) -> Option<String> {
    pane.active.clone()
}

/// Open a page in one pane. Only one occurrence of a page may exist inside a
/// pane, but duplicate resources may be split across panes. Opening selects it.
pub fn open_tab(pane: &mut SidebarPaneState, mut tab: SidebarTabState) -> String {
    if let Some(existing) = pane.tabs.iter_mut().find(|existing| {
        existing.id == tab.id
            && same_identity(
                existing,
                &tab.id,
                tab.resource.as_deref(),
                tab.content_key.as_deref(),
            )
    }) {
        pane.active = Some(occurrence_key(existing));
        return occurrence_key(existing);
    }
    let used: BTreeSet<u64> = pane
        .tabs
        .iter()
        .filter(|other| other.id == tab.id)
        .map(|tab| tab.occurrence)
        .collect();
    let mut occurrence = 1;
    while used.contains(&occurrence) {
        occurrence += 1;
    }
    tab.occurrence = occurrence;
    let key = occurrence_key(&tab);
    pane.tabs.push(tab);
    pane.active = Some(key.clone());
    key
}

pub fn close_tab(
    pane: &mut SidebarPaneState,
    occurrence_key_value: &str,
) -> Option<SidebarTabState> {
    let index = pane
        .tabs
        .iter()
        .position(|tab| occurrence_key(tab) == occurrence_key_value)?;
    let removed = pane.tabs.remove(index);
    if pane.active.as_deref() == Some(occurrence_key_value) {
        pane.active = pane
            .tabs
            .get(index)
            .or_else(|| pane.tabs.last())
            .map(occurrence_key);
    }
    Some(removed)
}

/// Split the active or requested tab into the secondary dock. The guide tab is
/// the host's stable root and is protected from moving.
pub fn split_tab(layout: &mut SidebarRightLayout, occurrence_key_value: &str) -> Option<String> {
    let location = locate_active_or_key(layout, occurrence_key_value)?;
    if location.surface == SidebarSurface::Dock {
        return Some(location.pane);
    }
    let source = pane_mut(layout, &location.pane)?;
    let index = source
        .tabs
        .iter()
        .position(|tab| occurrence_key(tab) == occurrence_key_value)?;
    if source.tabs[index].guide {
        return None;
    }
    let tab = source.tabs.remove(index);
    if source.active.as_deref() == Some(occurrence_key_value) {
        source.active = source
            .tabs
            .get(index)
            .or_else(|| source.tabs.last())
            .map(occurrence_key);
    }
    let secondary = layout
        .secondary
        .get_or_insert_with(|| SidebarPaneState::new("secondary", SidebarPaneKind::Secondary));
    let key = open_tab(secondary, tab);
    layout.active_surface = SidebarSurface::Dock;
    layout.revision += 1;
    Some(key)
}

fn locate_active_or_key(layout: &SidebarRightLayout, key: &str) -> Option<TabLocation> {
    for (pane, surface) in panes(layout) {
        if pane.tabs.iter().any(|tab| occurrence_key(tab) == key) {
            return Some(TabLocation {
                pane: pane.id.clone(),
                surface,
                occurrence: key.rsplit('#').next()?.parse().ok()?,
            });
        }
    }
    let active = active_key(&layout.primary)?;
    layout
        .primary
        .tabs
        .iter()
        .find(|tab| occurrence_key(tab) == active)
        .map(|tab| TabLocation {
            pane: layout.primary.id.clone(),
            surface: SidebarSurface::Sidebar,
            occurrence: tab.occurrence,
        })
}

fn panes(layout: &SidebarRightLayout) -> Vec<(&SidebarPaneState, SidebarSurface)> {
    let mut out = vec![(&layout.primary, SidebarSurface::Sidebar)];
    if let Some(secondary) = &layout.secondary {
        out.push((secondary, SidebarSurface::Dock));
    }
    for pane in layout.floating.values() {
        out.push((pane, SidebarSurface::Floating));
    }
    out
}

/// Float one non-guide tab. Floating panes hold exactly one tab in the oracle.
pub fn float_tab(layout: &mut SidebarRightLayout, occurrence_key_value: &str) -> Option<String> {
    let location = locate_active_or_key(layout, occurrence_key_value)?;
    if location.surface == SidebarSurface::Floating {
        return Some(location.pane);
    }
    let source = pane_mut(layout, &location.pane)?;
    let index = source
        .tabs
        .iter()
        .position(|tab| occurrence_key(tab) == occurrence_key_value)?;
    if source.tabs[index].guide {
        return None;
    }
    let tab = source.tabs.remove(index);
    if source.active.as_deref() == Some(occurrence_key_value) {
        source.active = source
            .tabs
            .get(index)
            .or_else(|| source.tabs.last())
            .map(occurrence_key);
    }
    let pane_id = format!("floating-{}-{}", tab.id, tab.occurrence);
    let z = layout
        .floating
        .values()
        .map(|pane| pane.z)
        .max()
        .unwrap_or(0)
        + 1;
    let mut floating = SidebarPaneState::new(pane_id.clone(), SidebarPaneKind::Floating);
    floating.z = z;
    floating.width = 420.0;
    floating.height = Some(480.0);
    floating.x = Some(72.0 + 24.0 * z as f32);
    floating.y = Some(72.0 + 24.0 * z as f32);
    open_tab(&mut floating, tab);
    layout.floating.insert(pane_id.clone(), floating);
    layout.active_surface = SidebarSurface::Floating;
    layout.revision += 1;
    Some(pane_id)
}

/// Dock a floating pane into the primary/sidebar surface, preserving the tab.
pub fn dock_tab(layout: &mut SidebarRightLayout, pane_id: &str) -> Option<String> {
    let floating = layout.floating.remove(pane_id)?;
    let key = active_key(&floating).or_else(|| floating.tabs.first().map(occurrence_key))?;
    let tab = floating
        .tabs
        .into_iter()
        .find(|tab| occurrence_key(&tab) == key)?;
    let target = if let Some(secondary) = &mut layout.secondary {
        secondary
    } else {
        &mut layout.primary
    };
    let result = open_tab(target, tab);
    layout.active_surface = if layout.secondary.is_some() {
        SidebarSurface::Dock
    } else {
        SidebarSurface::Sidebar
    };
    layout.revision += 1;
    Some(result)
}

pub fn remove_empty_secondary(layout: &mut SidebarRightLayout) {
    if layout
        .secondary
        .as_ref()
        .is_some_and(|pane| pane.tabs.is_empty())
    {
        layout.secondary = None;
    }
}

/// Clamp sidebar/floating geometry to visible externally-facing bounds.
pub fn clamp_sidebar_width(width: f32, container: f32) -> f32 {
    width.clamp(MIN_WIDTH, MAX_WIDTH.min((container - 96.0).max(MIN_WIDTH)))
}

pub fn clamp_floating_position(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    viewport_width: f32,
    viewport_height: f32,
) -> (f32, f32) {
    let width = width.min(MAX_FLOATING_WIDTH).min(viewport_width.max(160.0));
    let height = height
        .min(MAX_FLOATING_HEIGHT)
        .min(viewport_height.max(120.0));
    (
        x.clamp(0.0, (viewport_width - width).max(0.0)),
        y.clamp(0.0, (viewport_height - height).max(0.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_float_and_dock_preserve_occurrences() {
        let mut layout = SidebarRightLayout::default();
        let key = open_tab(
            &mut layout.primary,
            SidebarTabState::new("files", "Files", Some("/x".into())),
        );
        assert!(split_tab(&mut layout, &key).is_some());
        assert_eq!(layout.secondary.as_ref().unwrap().tabs.len(), 1);
        let floating = float_tab(&mut layout, &key).unwrap();
        assert!(layout.floating.contains_key(&floating));
        assert!(dock_tab(&mut layout, &floating).is_some());
        assert!(!layout.floating.contains_key(&floating));
    }

    #[test]
    fn guide_cannot_leave_primary() {
        let mut layout = SidebarRightLayout::default();
        let mut guide = SidebarTabState::new("guide", "Guide", None);
        guide.guide = true;
        let key = open_tab(&mut layout.primary, guide);
        assert_eq!(split_tab(&mut layout, &key), None);
        assert_eq!(float_tab(&mut layout, &key), None);
        assert!(layout.primary.tabs[0].guide);
    }
}
