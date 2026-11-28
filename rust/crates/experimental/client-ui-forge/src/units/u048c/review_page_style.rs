//! Native translation of `review-page/ReviewPage.module.css`.
//!
//! GPUI has no stylesheet, so the sheet's semantics live here as typed layout
//! constants and decision functions. Every constant names the CSS class and
//! declaration it translates; the container queries become `page_layout`,
//! which decides which columns show at a width, exactly as the sheet's
//! `880px` and `960px` breakpoints do.

/// Below this page width in px one column shows: the list, or the detail with a back button.
pub const ONE_COLUMN_BELOW: f32 = 880.0;

/// Below this width in px the summary grid drops its status column.
pub const SUMMARY_ONE_COLUMN_BELOW: f32 = 960.0;

/// List column minimum width in px (`minmax(260px, 320px)`).
pub const LIST_COLUMN_MIN: f32 = 260.0;

/// List column maximum width in px.
pub const LIST_COLUMN_MAX: f32 = 320.0;

/// `.page` font size in px (`--dsh-content-font-size-secondary` fallback).
pub const PAGE_FONT_SIZE: f32 = 13.0;

/// `.page` line height in px.
pub const PAGE_LINE_HEIGHT: f32 = 20.0;

/// `.listHeader` padding: top/right/bottom/left.
pub const LIST_HEADER_PADDING: (f32, f32, f32, f32) = (14.0, 12.0, 8.0, 16.0);

/// `.listTitle` font size / weight / line height.
pub const LIST_TITLE_SIZE: f32 = 15.0;
pub const LIST_TITLE_LINE_HEIGHT: f32 = 22.0;

/// `.search` horizontal and bottom padding.
pub const SEARCH_PADDING_X: f32 = 12.0;
pub const SEARCH_PADDING_BOTTOM: f32 = 8.0;

/// `.listBody` horizontal and bottom padding.
pub const LIST_BODY_PADDING_X: f32 = 8.0;
pub const LIST_BODY_PADDING_BOTTOM: f32 = 12.0;

/// `.iconButton` box.
pub const ICON_BUTTON_SIZE: f32 = 28.0;

/// `.openUrl` margin bottom and padding.
pub const OPEN_URL_MARGIN_BOTTOM: f32 = 8.0;
pub const OPEN_URL_PADDING: (f32, f32) = (8.0, 10.0);

/// Gap before a `.section` that follows another.
pub const SECTION_GAP: f32 = 8.0;

/// `.sectionHeader` padding and font size.
pub const SECTION_HEADER_PADDING: (f32, f32) = (6.0, 8.0);
pub const SECTION_HEADER_SIZE: f32 = 12.0;
pub const SECTION_HEADER_GAP: f32 = 6.0;

/// `.chevron` rotation of the closed state in degrees, and its transition.
pub const CHEVRON_CLOSED_ROTATION: f32 = -90.0;
pub const CHEVRON_TRANSITION_MS: u32 = 120;

/// `.sectionEmpty`/`.sectionMore` margins.
pub const SECTION_NOTE_MARGIN: (f32, f32, f32, f32) = (2.0, 8.0, 6.0, 26.0);

/// `.item` padding and internal gap.
pub const ITEM_PADDING: f32 = 8.0;
pub const ITEM_GAP: f32 = 8.0;

/// `.itemMeta` and `.itemHint` font metrics.
pub const META_SIZE: f32 = 12.0;
pub const META_LINE_HEIGHT: f32 = 18.0;

/// `.itemTitle` line clamp.
pub const ITEM_TITLE_LINE_CLAMP: u32 = 2;

/// `.compactItem` row: one 32px row per change request, sized like a Session list row.
pub const COMPACT_ITEM_HEIGHT: f32 = 32.0;
pub const COMPACT_ITEM_PADDING_X: f32 = 8.0;
pub const COMPACT_ITEM_GAP: f32 = 8.0;

/// `.compactTime` font size.
pub const COMPACT_TIME_SIZE: f32 = 10.0;

/// `.compactCard` hover card: max width, font metrics, and gap.
pub const COMPACT_CARD_MAX_WIDTH: f32 = 320.0;
pub const COMPACT_CARD_SIZE: f32 = 12.0;
pub const COMPACT_CARD_LINE_HEIGHT: f32 = 18.0;
pub const COMPACT_CARD_GAP: f32 = 4.0;
pub const COMPACT_CARD_TITLE_SIZE: f32 = 13.0;

/// `.tabBadge` metrics.
pub const TAB_BADGE_MIN_WIDTH: f32 = 16.0;
pub const TAB_BADGE_HEIGHT: f32 = 16.0;
pub const TAB_BADGE_PADDING_X: f32 = 4.0;
pub const TAB_BADGE_RADIUS: f32 = 8.0;
pub const TAB_BADGE_SIZE: f32 = 10.0;

/// `.notice` metrics.
pub const NOTICE_MARGIN: (f32, f32, f32, f32) = (2.0, 4.0, 8.0, 4.0);
pub const NOTICE_PADDING: (f32, f32) = (8.0, 10.0);
pub const NOTICE_GAP: f32 = 6.0;
pub const NOTICE_SIZE: f32 = 12.0;
pub const NOTICE_LINE_HEIGHT: f32 = 18.0;

/// Skeleton rows copy the boxes of `.sectionHeader`, `.item`, and `.compactItem`:
/// each bar sits on the line of the text it stands for.
pub const SKELETON_HEADER_HEIGHT: f32 = 32.0;
pub const SKELETON_HEADING_WIDTH: f32 = 72.0;
pub const SKELETON_HEADING_HEIGHT: f32 = 10.0;
pub const SKELETON_GLYPH_SIZE: f32 = 16.0;
/// A 10px bar centered on a 20px title line.
pub const SKELETON_BAR_HEIGHT: f32 = 10.0;
pub const SKELETON_BAR_MARGIN_Y: f32 = 5.0;
/// An 8px bar centered on the 18px meta line, 2px below the title.
pub const SKELETON_META_HEIGHT: f32 = 8.0;
pub const SKELETON_META_MARGIN_TOP: f32 = 7.0;
pub const SKELETON_TIME_WIDTH: f32 = 28.0;
pub const SKELETON_TIME_HEIGHT: f32 = 8.0;

/// `.empty`/`.centered` padding and gaps.
pub const EMPTY_PADDING: (f32, f32) = (32.0, 16.0);
pub const EMPTY_GAP: f32 = 4.0;
pub const EMPTY_HINT_MAX_WIDTH: f32 = 420.0;
pub const EMPTY_HINT_SIZE: f32 = 12.0;

/// `.actions` gap and top margin.
pub const ACTIONS_GAP: f32 = 8.0;
pub const ACTIONS_MARGIN_TOP: f32 = 8.0;

/// `.detailHeader` padding; the border under it is 0.5px.
pub const DETAIL_HEADER_PADDING: (f32, f32, f32) = (12.0, 20.0, 0.0);
pub const DETAIL_BORDER_WIDTH: f32 = 0.5;

/// `.detailBar` minimum height and gap.
pub const DETAIL_BAR_MIN_HEIGHT: f32 = 32.0;
pub const DETAIL_BAR_GAP: f32 = 8.0;

/// `.stateChip` metrics.
pub const STATE_CHIP_PADDING_X: f32 = 8.0;
pub const STATE_CHIP_PADDING_Y: f32 = 1.0;
pub const STATE_CHIP_GAP: f32 = 4.0;
pub const STATE_CHIP_SIZE: f32 = 12.0;

/// `.label`/`.labelMore` metrics.
pub const LABEL_PADDING_X: f32 = 8.0;
pub const LABEL_BORDER_WIDTH: f32 = 0.5;
pub const LABEL_SIZE: f32 = 12.0;
pub const LABEL_LINE_HEIGHT: f32 = 18.0;
pub const LABELS_GAP: f32 = 4.0;
pub const LABELS_SLOT_BASIS: f32 = 120.0;

/// `.readyAction` metrics.
pub const READY_ACTION_HEIGHT: f32 = 32.0;
pub const READY_ACTION_PADDING_X: f32 = 14.0;
pub const READY_ACTION_SIZE: f32 = 13.0;

/// `.detailTitle` metrics.
pub const DETAIL_TITLE_SIZE: f32 = 20.0;
pub const DETAIL_TITLE_LINE_HEIGHT: f32 = 28.0;
pub const DETAIL_TITLE_MARGIN: (f32, f32) = (8.0, 4.0);

/// `.detailMeta` metrics.
pub const DETAIL_META_SIZE: f32 = 12.0;
pub const DETAIL_META_GAP_X: f32 = 6.0;

/// `.tabs` metrics.
pub const TABS_GAP: f32 = 4.0;
pub const TABS_MARGIN_TOP: f32 = 8.0;
pub const TAB_PADDING: (f32, f32) = (8.0, 10.0);
pub const TAB_GAP: f32 = 6.0;
pub const TAB_BORDER_WIDTH: f32 = 2.0;

/// `.summary` grid: the document column, the 280–340px status column, the gap, and padding.
pub const SUMMARY_STATUS_MIN: f32 = 280.0;
pub const SUMMARY_STATUS_MAX: f32 = 340.0;
pub const SUMMARY_GAP: f32 = 24.0;
pub const SUMMARY_PADDING: (f32, f32, f32, f32) = (16.0, 20.0, 24.0, 20.0);

/// `.facts` gap.
pub const FACTS_GAP: f32 = 12.0;

/// `.statusRows` grid columns: 24px icon, the value, trailing, 12px chevron.
pub const STATUS_ROWS_ICON: f32 = 24.0;
pub const STATUS_ROWS_CHEVRON: f32 = 12.0;
pub const STATUS_ROWS_GAP_X: f32 = 8.0;
pub const STATUS_ROWS_PADDING: f32 = 4.0;

/// `.statusHead` metrics.
pub const STATUS_HEAD_MIN_HEIGHT: f32 = 34.0;
pub const STATUS_HEAD_PADDING_X: f32 = 12.0;
pub const STATUS_HEAD_SIZE: f32 = 12.0;

/// `.statusLine` metrics; the width of a reviewer's avatar starts every line's text on one axis.
pub const STATUS_LINE_MIN_HEIGHT: f32 = 30.0;
pub const STATUS_LINE_PADDING_X: f32 = 8.0;
pub const STATUS_LINE_GAP: f32 = 8.0;
pub const STATUS_ICON_WIDTH: f32 = 20.0;

/// `.navCount` badge metrics.
pub const NAV_COUNT_MIN_WIDTH: f32 = 14.0;
pub const NAV_COUNT_PADDING_X: f32 = 3.0;
pub const NAV_COUNT_SIZE: f32 = 10.0;
pub const NAV_COUNT_LINE_HEIGHT: f32 = 14.0;
pub const NAV_COUNT_WIDE_SIZE: f32 = 12.0;

/// `.chatBar` metrics.
pub const CHAT_BAR_PADDING: (f32, f32) = (10.0, 20.0);
pub const CHAT_BAR_GAP: f32 = 8.0;
pub const CHAT_PROMPTS_GAP: f32 = 6.0;
pub const CHAT_ACTIONS_GAP: f32 = 4.0;

/// Narrow-layout padding of the detail header and summary below 880px.
pub const NARROW_DETAIL_PADDING_X: f32 = 12.0;
pub const NARROW_SUMMARY_PADDING: f32 = 12.0;

/// Which columns the page shows at one width, as the container queries decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageLayout {
    /// Whether the list column shows.
    pub list: bool,
    /// Whether the detail column shows.
    pub detail: bool,
    /// Whether the back button shows (only in the one-column detail).
    pub back_button: bool,
    /// Whether the list-toggle button shows (hidden in the narrow layout).
    pub list_toggle: bool,
    /// Whether the summary grid keeps its status column.
    pub summary_two_columns: bool,
    /// Horizontal padding of the detail header in px.
    pub detail_padding_x: f32,
    /// Padding of the summary in px.
    pub summary_padding: (f32, f32, f32, f32),
}

/// Decide the layout at one container width.
///
/// `detail_open` is whether a change request is open in the detail column and
/// `list_hidden` whether the user collapsed the list, mirroring the `.pageDetail`
/// and `.pageListHidden` modifiers of the sheet.
pub fn page_layout(width: f32, detail_open: bool, list_hidden: bool) -> PageLayout {
    if width <= ONE_COLUMN_BELOW {
        // One column: the list, or the detail with a back button. The narrow
        // rules show the detail whenever one is open and the list otherwise;
        // the hidden-list modifier changes nothing more at this width.
        let _ = list_hidden;
        let detail = detail_open;
        let list = !detail_open;
        PageLayout {
            list,
            detail,
            back_button: detail,
            list_toggle: false,
            summary_two_columns: width > SUMMARY_ONE_COLUMN_BELOW,
            detail_padding_x: NARROW_DETAIL_PADDING_X,
            summary_padding: (
                NARROW_SUMMARY_PADDING,
                NARROW_SUMMARY_PADDING,
                NARROW_SUMMARY_PADDING,
                NARROW_SUMMARY_PADDING,
            ),
        }
    } else {
        PageLayout {
            list: !list_hidden,
            detail: true,
            back_button: false,
            list_toggle: true,
            summary_two_columns: width > SUMMARY_ONE_COLUMN_BELOW,
            detail_padding_x: 20.0,
            summary_padding: SUMMARY_PADDING,
        }
    }
}

/// Width of the list column at one page width in the two-column layout:
/// `minmax(260px, 320px)` never shrinks under 260 nor grows over 320.
pub fn list_column_width(preferred: f32) -> f32 {
    preferred.clamp(LIST_COLUMN_MIN, LIST_COLUMN_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_layout_shows_both_columns() {
        let layout = page_layout(1200.0, true, false);
        assert!(layout.list);
        assert!(layout.detail);
        assert!(!layout.back_button);
        assert!(layout.list_toggle);
        assert!(layout.summary_two_columns);
    }

    #[test]
    fn narrow_layout_picks_one_column() {
        let detail = page_layout(800.0, true, false);
        assert!(!detail.list);
        assert!(detail.detail);
        assert!(detail.back_button);
        assert!(!detail.list_toggle);
        let list = page_layout(800.0, false, false);
        assert!(list.list);
        assert!(!list.detail);
        assert!(!list.back_button);
    }

    #[test]
    fn hidden_list_yields_to_detail_and_back() {
        let layout = page_layout(800.0, true, true);
        assert!(!layout.list);
        assert!(layout.detail);
        let layout = page_layout(800.0, false, true);
        assert!(layout.list);
        assert!(!layout.detail);
    }

    #[test]
    fn summary_column_drops_below_960() {
        assert!(!page_layout(950.0, true, false).summary_two_columns);
        assert!(page_layout(961.0, true, false).summary_two_columns);
        // The narrow layout's summary padding replaces the wide one.
        assert_eq!(
            page_layout(800.0, true, false).summary_padding,
            (12.0, 12.0, 12.0, 12.0)
        );
    }

    #[test]
    fn list_width_clamps() {
        assert_eq!(list_column_width(200.0), 260.0);
        assert_eq!(list_column_width(290.0), 290.0);
        assert_eq!(list_column_width(400.0), 320.0);
    }
}
