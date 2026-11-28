//! Slot-owned tab information derived from committed store and navigation snapshots.

use dsh_client_ui_dockkit::units::u128a::{PaneHost, TabId, find_tab_pane};

use super::contract::{
    PanelInfo, ShortcutCatalogEntry, SidebarInfo, SidebarRightTabActions, SidebarRightTabInfo,
    SidebarRightTabNavigation, TabInfoRecord,
};
use super::stores::SidebarRightState;
use super::tab_domain::AbortSignal;

/// Stable dispatch inputs normally bound by the slot framework.
pub struct TabHookContext {
    pub shortcuts: Vec<ShortcutCatalogEntry>,
    pub tab_id: TabId,
    pub title: bool,
    pub fullscreen: bool,
    pub active: bool,
    pub signal: AbortSignal,
    pub actions: SidebarRightTabActions,
}

/// Derive one tab's live information. This is the same pure projection the
/// React hook computes after framework subscriptions have read the inputs.
pub fn tab_info(
    state: &SidebarRightState,
    session_id: &str,
    navigation: Option<SidebarRightTabNavigation>,
    context: &TabHookContext,
) -> Result<SidebarRightTabInfo, String> {
    let layout = state
        .by_session
        .get(session_id)
        .map(|surface| &surface.layout);
    let (Some(layout), Some(tab), Some(navigation)) = (
        layout,
        layout.and_then(|layout| layout.tabs.get(&context.tab_id)),
        navigation,
    ) else {
        return Err(format!(
            "sidebarRight: tab \"{}\" is not committed in session \"{session_id}\"",
            context.tab_id
        ));
    };
    let pane = find_tab_pane(layout, &context.tab_id).map_err(|error| error.to_string())?;
    let visible = context.active
        && (pane.host == PaneHost::Float
            || (layout.expanded
                && (context.title || pane.active_tab_id.as_ref() == Some(&context.tab_id))));
    Ok(SidebarRightTabInfo {
        sidebar: SidebarInfo {
            expanded: layout.expanded,
            fullscreen: context.fullscreen,
        },
        panel: PanelInfo {
            id: pane.id.clone(),
            is_floating: pane.host == PaneHost::Float,
        },
        tab: TabInfoRecord {
            id: tab.id.clone(),
            kind: tab.kind.clone(),
            content_id: tab.content_id.clone(),
            title: tab.title.clone(),
            visible,
            navigation,
            signal: context.signal.clone(),
            actions: context.actions.clone(),
            refresh_shortcut: context
                .shortcuts
                .iter()
                .find(|row| row.id == "page.refresh")
                .cloned(),
        },
    })
}

/// Forward the framework-bound tab hook to guide content. In Rust this is an
/// identity projection function and exists to document the guide chain seam.
pub fn guide_tab_info<T>(use_tab_info: T) -> T {
    use_tab_info
}
