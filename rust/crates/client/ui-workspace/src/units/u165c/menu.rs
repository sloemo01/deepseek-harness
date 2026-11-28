//! Grouping/ordering/archived-filter view-options menu model, ported from the
//! `ViewOptionsMenu` in `rows/WorkspaceBrowser.tsx`.

use crate::units::u163a::stores::SessionGroupBy;
use crate::units::u163a::tree::{ArchivedFilter, SessionOrderBy};

/// One row of the view-options menu. Separators and labels carry no pick.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewMenuRow {
    Label(&'static str),
    Item(&'static str),
    Separator,
}

/// The fixed menu layout: three labeled sections in declaration order.
pub fn view_menu_rows() -> &'static [ViewMenuRow] {
    use ViewMenuRow::{Item, Label, Separator};
    &[
        Label("group-by"),
        Item("workspace"),
        Item("workspace-tree"),
        Item("flat"),
        Separator,
        Label("order-by"),
        Item("manual"),
        Item("updated"),
        Separator,
        Label("filter-by"),
        Item("hide-archived"),
        Item("show-archived"),
        Item("only-archived"),
    ]
}

/// Locale keys per row, resolved by the renderer.
pub fn view_menu_label_key(row: &ViewMenuRow) -> Option<&'static str> {
    match row {
        ViewMenuRow::Label("group-by") => Some("groupBy.label"),
        ViewMenuRow::Label("order-by") => Some("orderBy.label"),
        ViewMenuRow::Label("filter-by") => Some("filterBy.label"),
        ViewMenuRow::Item("workspace") => Some("groupBy.workspace"),
        ViewMenuRow::Item("workspace-tree") => Some("groupBy.workspaceTree"),
        ViewMenuRow::Item("flat") => Some("groupBy.flat"),
        ViewMenuRow::Item("manual") => Some("orderBy.manual"),
        ViewMenuRow::Item("updated") => Some("orderBy.updated"),
        ViewMenuRow::Item("hide-archived") => Some("viewOptions.hideArchived"),
        ViewMenuRow::Item("show-archived") => Some("viewOptions.showArchived"),
        ViewMenuRow::Item("only-archived") => Some("viewOptions.onlyArchived"),
        _ => None,
    }
}

/// Icon glyph per item row, mirroring the JSX icon choices.
pub fn view_menu_icon(row: &ViewMenuRow) -> Option<&'static str> {
    match row {
        ViewMenuRow::Item("workspace") => Some("folder-close"),
        ViewMenuRow::Item("workspace-tree") => Some("workspace-tree-outline"),
        ViewMenuRow::Item("flat") => Some("flat-list-outline"),
        ViewMenuRow::Item("manual") => Some("chevrons-up-down-outline"),
        ViewMenuRow::Item("updated") => Some("clock-outline"),
        ViewMenuRow::Item("hide-archived") => Some("archive-off-outline"),
        ViewMenuRow::Item("show-archived") => Some("queue-outline"),
        ViewMenuRow::Item("only-archived") => Some("archive-check-outline"),
        _ => None,
    }
}

/// The menu id the current archived filter reads as selected.
pub fn archived_filter_menu_id(filter: ArchivedFilter) -> &'static str {
    match filter {
        ArchivedFilter::Default => "hide-archived",
        ArchivedFilter::Show => "show-archived",
        ArchivedFilter::Only => "only-archived",
    }
}

/// The menu id the grouping mode reads as selected.
pub fn group_by_menu_id(group_by: SessionGroupBy) -> &'static str {
    match group_by {
        SessionGroupBy::Workspace => "workspace",
        SessionGroupBy::WorkspaceTree => "workspace-tree",
        SessionGroupBy::Flat => "flat",
    }
}

/// The menu id the ordering mode reads as selected.
pub fn order_by_menu_id(order_by: SessionOrderBy) -> &'static str {
    match order_by {
        SessionOrderBy::Manual => "manual",
        SessionOrderBy::Updated => "updated",
    }
}

/// A confirmed menu selection, split by which view choice it drives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewMenuPick {
    Group(SessionGroupBy),
    Order(SessionOrderBy),
    ArchivedFilter(ArchivedFilter),
}

/// Interpret a selected menu id exactly as the menu's `onSelect` dispatch.
pub fn interpret_menu_selection(id: &str) -> Option<ViewMenuPick> {
    match id {
        "workspace" => Some(ViewMenuPick::Group(SessionGroupBy::Workspace)),
        "workspace-tree" => Some(ViewMenuPick::Group(SessionGroupBy::WorkspaceTree)),
        "flat" => Some(ViewMenuPick::Group(SessionGroupBy::Flat)),
        "manual" => Some(ViewMenuPick::Order(SessionOrderBy::Manual)),
        "updated" => Some(ViewMenuPick::Order(SessionOrderBy::Updated)),
        "hide-archived" => Some(ViewMenuPick::ArchivedFilter(ArchivedFilter::Default)),
        "show-archived" => Some(ViewMenuPick::ArchivedFilter(ArchivedFilter::Show)),
        "only-archived" => Some(ViewMenuPick::ArchivedFilter(ArchivedFilter::Only)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_has_label_and_icon() {
        for row in view_menu_rows() {
            if matches!(row, ViewMenuRow::Item(_)) {
                assert!(view_menu_label_key(row).is_some(), "{row:?} label");
                assert!(view_menu_icon(row).is_some(), "{row:?} icon");
            }
        }
    }

    #[test]
    fn selection_mapping_is_complete() {
        for row in view_menu_rows() {
            if let ViewMenuRow::Item(id) = row {
                assert!(interpret_menu_selection(id).is_some(), "{id}");
            }
        }
        assert!(interpret_menu_selection("group-by").is_none());
    }

    #[test]
    fn selected_ids_round_trip() {
        assert_eq!(
            interpret_menu_selection(group_by_menu_id(SessionGroupBy::WorkspaceTree)),
            Some(ViewMenuPick::Group(SessionGroupBy::WorkspaceTree))
        );
        assert_eq!(
            interpret_menu_selection(order_by_menu_id(SessionOrderBy::Manual)),
            Some(ViewMenuPick::Order(SessionOrderBy::Manual))
        );
        assert_eq!(
            interpret_menu_selection(archived_filter_menu_id(ArchivedFilter::Only)),
            Some(ViewMenuPick::ArchivedFilter(ArchivedFilter::Only))
        );
    }
}
