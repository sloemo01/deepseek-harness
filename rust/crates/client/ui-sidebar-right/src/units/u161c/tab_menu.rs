//! Context-menu command model for one tab occurrence.

use dsh_client_ui_dockkit::units::u128a::TabId;

/// Context target kind. Only `Tab` produces tab menu content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SidebarContextTarget {
    Tab { session_id: String, tab_id: TabId },
    Pane,
    Empty,
}

/// Visible menu rows in oracle order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarTabMenuModel {
    pub session_id: String,
    pub tab_id: TabId,
    pub close: bool,
    pub close_others: bool,
    pub close_right: bool,
}

/// The React component renders nothing for non-tab targets and for a retained
/// view that is absent. `has_retained_view` is that second framework fact.
pub fn tab_menu_model(
    target: &SidebarContextTarget,
    has_retained_view: bool,
    can_close: bool,
    has_other_tabs: bool,
    has_tabs_right: bool,
) -> Option<SidebarTabMenuModel> {
    let SidebarContextTarget::Tab { session_id, tab_id } = target else {
        return None;
    };
    if !has_retained_view {
        return None;
    }
    Some(SidebarTabMenuModel {
        session_id: session_id.clone(),
        tab_id: tab_id.clone(),
        close: can_close,
        close_others: has_other_tabs,
        close_right: has_tabs_right,
    })
}
