//! Native interpretation of `ChangesTab.module.css`.
//!
//! GPUI has no stylesheet cascade, so the stylesheet is kept verbatim as the
//! migration oracle and every externally visible numeric/responsive decision
//! the chrome needs is exposed as typed data below. Renderers consume these
//! values rather than re-typing pixels.

/// Exact TypeScript oracle stylesheet, byte for byte.
pub const SOURCE_CSS: &str = include_str!("ChangesTab.module.css");

/// SHA-256 of [`SOURCE_CSS`], used by migration tests to detect accidental
/// drift from the TypeScript package.
pub const SOURCE_CSS_SHA256: &str =
    "e6ad22052899dede9e005f9b6e243390a054ed6c5b2e574b47aaeff746fd15db";

pub const ROOT_FONT_SIZE_PX: f32 = 12.0;
pub const ROOT_LINE_HEIGHT_PX: f32 = 18.0;

pub const HEADER_MIN_HEIGHT_PX: f32 = 44.0;
pub const HEADER_GAP_PX: f32 = 8.0;
pub const HEADER_PADDING_LEFT_PX: f32 = 14.0;
pub const HEADER_PADDING_RIGHT_PX: f32 = 8.0;
pub const HEADER_TITLE_FONT_SIZE_PX: f32 = 13.0;
pub const HEADER_TITLE_LINE_HEIGHT_PX: f32 = 20.0;
pub const HEADER_END_GAP_PX: f32 = 4.0;
pub const HEADER_BORDER_PX: f32 = 0.5;

pub const TOOLBAR_BORDER_PX: f32 = 0.5;
pub const TOOLBAR_MAIN_MIN_HEIGHT_PX: f32 = 38.0;
pub const TOOLBAR_MAIN_PADDING_Y_PX: f32 = 5.0;
pub const TOOLBAR_MAIN_PADDING_X_PX: f32 = 8.0;
pub const TOOLBAR_COLUMN_GAP_PX: f32 = 4.0;
pub const LENS_CELL_PADDING_X_PX: f32 = 8.0;

pub const SELECT_HEIGHT_PX: f32 = 28.0;
pub const SELECT_GAP_PX: f32 = 4.0;
pub const SELECT_PADDING_LEFT_PX: f32 = 8.0;
pub const SELECT_PADDING_RIGHT_PX: f32 = 6.0;

pub const COUNTS_GAP_PX: f32 = 6.0;
pub const TOTALS_PADDING_X_PX: f32 = 4.0;
pub const TOOLS_GAP_PX: f32 = 2.0;
pub const TOOL_SIZE_PX: f32 = 28.0;
pub const TOOL_ICON_SIZE_PX: f32 = 15.0;

pub const MENU_LIST_MIN_WIDTH_PX: f32 = 280.0;
pub const MENU_LIST_MAX_WIDTH_PX: f32 = 420.0;
pub const MENU_ROW_GAP_PX: f32 = 12.0;

pub const NOTICE_GAP_PX: f32 = 8.0;
pub const NOTICE_PADDING_Y_PX: f32 = 8.0;
pub const NOTICE_PADDING_X_PX: f32 = 14.0;
pub const NOTICE_BORDER_PX: f32 = 0.5;

pub const FILES_INSET_PX: f32 = 10.0;
pub const FILES_INSET_NARROW_PX: f32 = 6.0;
pub const FILE_GAP_PX: f32 = 12.0;
pub const FILE_GAP_NARROW_PX: f32 = 8.0;
pub const FILE_BORDER_PX: f32 = 0.5;
pub const FILE_HEADER_MIN_HEIGHT_PX: f32 = 36.0;
pub const FILE_HEADER_GAP_PX: f32 = 6.0;
pub const FILE_HEADER_PADDING_LEFT_PX: f32 = 8.0;
pub const FILE_HEADER_PADDING_RIGHT_PX: f32 = 4.0;
pub const FILE_TOGGLE_WIDTH_PX: f32 = 20.0;
pub const FILE_TOGGLE_HEIGHT_PX: f32 = 24.0;
pub const CHEVRON_TRANSITION_MS: u64 = 120;

pub const VIEWED_HEIGHT_PX: f32 = 24.0;
pub const VIEWED_GAP_PX: f32 = 6.0;
pub const VIEWED_PADDING_LEFT_PX: f32 = 6.0;
pub const VIEWED_PADDING_RIGHT_PX: f32 = 8.0;
pub const VIEWED_PADDING_RIGHT_NARROW_PX: f32 = 6.0;
pub const VIEWED_BORDER_PX: f32 = 0.5;

pub const BADGE_FONT_SIZE_PX: f32 = 11.0;
pub const BADGE_LINE_HEIGHT_PX: f32 = 18.0;
pub const BADGE_PADDING_X_PX: f32 = 6.0;
pub const BADGE_RADIUS_PX: f32 = 4.0;

pub const DIFF_LINE_HEIGHT_PX: f32 = 22.0;
pub const DIFF_NUMBER_WIDTH_EM: f32 = 3.5;
pub const DIFF_SIGN_WIDTH_EM: f32 = 1.4;
pub const DIFF_TEXT_PADDING_LEFT_PX: f32 = 6.0;
pub const DIFF_TEXT_PADDING_RIGHT_PX: f32 = 16.0;
pub const DIFF_NUMBER_PADDING_RIGHT_PX: f32 = 6.0;
pub const SPLIT_CELL_BORDER_PX: f32 = 0.5;

pub const NOTE_STACK_GAP_PX: f32 = 8.0;
pub const NOTE_STACK_PADDING_TOP_PX: f32 = 8.0;
pub const NOTE_STACK_PADDING_RIGHT_PX: f32 = 12.0;
pub const NOTE_STACK_PADDING_BOTTOM_PX: f32 = 10.0;

pub const GAP_MIN_HEIGHT_PX: f32 = 26.0;
pub const GAP_PADDING_X_PX: f32 = 12.0;
pub const GAP_GAP_PX: f32 = 6.0;
pub const GAP_STEPS_PADDING_START_PX: f32 = 7.0;
pub const GAP_STEP_WIDTH_PX: f32 = 22.0;
pub const GAP_STEP_HEIGHT_PX: f32 = 20.0;

pub const REVIEW_NOTICE_GAP_PX: f32 = 8.0;
pub const REVIEW_NOTICE_PADDING_PX: f32 = 10.0;
pub const REVIEW_FILE_PADDING_Y_PX: f32 = 12.0;
pub const REVIEW_FILE_HEADING_MARGIN_X_PX: f32 = 10.0;

pub const THREAD_COUNT_HEIGHT_PX: f32 = 20.0;
pub const THREAD_COUNT_PADDING_X_PX: f32 = 6.0;
pub const THREAD_COUNT_FONT_SIZE_PX: f32 = 11.0;
pub const THREADS_TOGGLE_HEIGHT_PX: f32 = 28.0;
pub const THREADS_TOGGLE_GAP_PX: f32 = 6.0;
pub const THREADS_TOGGLE_PADDING_X_PX: f32 = 8.0;
pub const THREADS_TOTAL_FONT_SIZE_PX: f32 = 11.0;
pub const THREADS_TOTAL_LINE_HEIGHT_PX: f32 = 16.0;
pub const THREADS_TOTAL_PADDING_X_PX: f32 = 5.0;

pub const ANNOTATION_MARGIN_PX: f32 = 10.0;
pub const ANNOTATION_MAX_WIDTH_PX: f32 = 720.0;
pub const ANNOTATION_BORDER_PX: f32 = 0.5;
pub const OUTDATED_ANNOTATIONS_BORDER_PX: f32 = 0.5;
pub const OUTDATED_TITLE_PADDING_TOP_PX: f32 = 8.0;
pub const OUTDATED_TITLE_PADDING_X_PX: f32 = 12.0;

pub const MENU_PLUGINS_GAP_TOP_PX: f32 = 4.0;
pub const MENU_PLUGINS_BORDER_PX: f32 = 0.5;

/// Breakpoints expressed by the stylesheet's container queries.
pub const WIDTH_TREE_LAYOUT_PX: f32 = 760.0;
pub const WIDTH_HEADER_SUFFIX_PX: f32 = 520.0;
pub const WIDTH_COMPACT_HEADER_PX: f32 = 380.0;
pub const WIDTH_COMPACT_THREAD_COUNT_PX: f32 = 479.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResponsiveLayout {
    /// `min-width: 760px`: the tree pane and its toolbar lens cell may show.
    pub wide_tree_layout: bool,
    /// `max-width: 520px`: header suffix and the viewed label hide.
    pub narrow_chrome: bool,
    /// `max-width: 380px`: branch/arrow hide and file insets compact.
    pub very_narrow: bool,
    /// `max-width: 479px`: unresolved-thread buttons use the bare count.
    pub compact_thread_count: bool,
}

pub fn responsive_layout(width: f32) -> ResponsiveLayout {
    ResponsiveLayout {
        wide_tree_layout: width >= WIDTH_TREE_LAYOUT_PX,
        narrow_chrome: width <= WIDTH_HEADER_SUFFIX_PX,
        very_narrow: width <= WIDTH_COMPACT_HEADER_PX,
        compact_thread_count: width <= WIDTH_COMPACT_THREAD_COUNT_PX,
    }
}

/// Levels written by `observeToolbarFold`: level 1 folds plugin tools and
/// view controls; level 2 also folds tests/lens controls; level 3 also folds
/// refresh and shortens the file-list control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ToolbarFold {
    None,
    PluginsAndViews,
    TestsAndLens,
    Refresh,
}

impl ToolbarFold {
    pub fn from_level(level: u8) -> Self {
        match level {
            1 => Self::PluginsAndViews,
            2 => Self::TestsAndLens,
            3.. => Self::Refresh,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolbarVisibility {
    pub plugins: bool,
    pub view_controls: bool,
    pub tests: bool,
    pub unchosen_lens_menu: bool,
    pub refresh: bool,
    pub more_menu: bool,
    pub progress_full_label: bool,
    pub progress_compact_label: bool,
    pub files_slot_may_shrink: bool,
}

pub fn toolbar_visibility(fold: ToolbarFold) -> ToolbarVisibility {
    let level1 = fold >= ToolbarFold::PluginsAndViews;
    let level2 = fold >= ToolbarFold::TestsAndLens;
    let level3 = fold >= ToolbarFold::Refresh;
    ToolbarVisibility {
        plugins: !level1,
        view_controls: !level1,
        tests: !level2,
        unchosen_lens_menu: !level2,
        refresh: !level3,
        more_menu: level1,
        progress_full_label: !level2,
        progress_compact_label: level2,
        files_slot_may_shrink: level3,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilesGeometry {
    pub inset: f32,
    pub file_gap: f32,
}

pub fn files_geometry(width: f32) -> FilesGeometry {
    let narrow = responsive_layout(width).very_narrow;
    FilesGeometry {
        inset: if narrow {
            FILES_INSET_NARROW_PX
        } else {
            FILES_INSET_PX
        },
        file_gap: if narrow {
            FILE_GAP_NARROW_PX
        } else {
            FILE_GAP_PX
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffPaintKind {
    Added,
    Deleted,
    Context,
    Empty,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiffGrid {
    pub row_height: f32,
    pub number_width_em: f32,
    pub sign_width_em: f32,
    pub wrap: bool,
    pub split: bool,
    pub review_gutter: bool,
    pub single_side: bool,
}

impl DiffGrid {
    pub fn unified(wrap: bool) -> Self {
        Self {
            row_height: DIFF_LINE_HEIGHT_PX,
            number_width_em: DIFF_NUMBER_WIDTH_EM,
            sign_width_em: DIFF_SIGN_WIDTH_EM,
            wrap,
            split: false,
            review_gutter: false,
            single_side: false,
        }
    }

    pub fn split(wrap: bool, review_gutter: bool) -> Self {
        Self {
            split: true,
            review_gutter,
            ..Self::unified(wrap)
        }
    }

    /// Height of the not-yet-reached placeholder, `calc(rows * 22px)`.
    pub fn unreached_height(rows: usize) -> f32 {
        rows as f32 * DIFF_LINE_HEIGHT_PX
    }
}

/// Ordered class names of the oracle. Keeping the inventory typed prevents a
/// renderer from silently dropping a state-specific surface.
pub const CLASS_NAMES: &[&str] = &[
    "root",
    "header",
    "headerIcon",
    "headerTitle",
    "headerNumber",
    "headerNote",
    "headerHead",
    "headerArrow",
    "headerSuffix",
    "headerEnd",
    "toolbar",
    "lensCell",
    "toolbarMain",
    "lensMenu",
    "spacer",
    "progressSlot",
    "foldTests",
    "foldPlugins",
    "lensSlot",
    "filesSlot",
    "select",
    "counts",
    "totals",
    "added",
    "deleted",
    "tools",
    "tool",
    "compareIcon",
    "more",
    "menuRow",
    "menuPath",
    "menuList",
    "notice",
    "noticeAction",
    "body",
    "treeToggle",
    "files",
    "actions",
    "centered",
    "file",
    "fileHeader",
    "fileToggle",
    "fileTitle",
    "fileIcon",
    "filePath",
    "fileSpacer",
    "chevron",
    "changedTag",
    "changedText",
    "viewed",
    "viewedLabel",
    "badge",
    "code",
    "unreached",
    "line",
    "pair",
    "cell",
    "text",
    "number",
    "sign",
    "add",
    "del",
    "context",
    "empty",
    "notes",
    "noteCell",
    "noteStack",
    "gap",
    "gapSteps",
    "gapStep",
    "fileNote",
    "reviewNotice",
    "headerAction",
    "reviewFile",
    "threadCount",
    "threadCountNumber",
    "threadCountText",
    "threadsToggle",
    "threadsTotal",
    "annotation",
    "outdatedAnnotations",
    "outdatedAnnotationsTitle",
    "lensFold",
    "lensFoldText",
    "lensFoldAction",
    "menuPlugins",
];

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn stylesheet_is_the_exact_oracle() {
        assert_eq!(SOURCE_CSS.len(), 21_749);
        assert_eq!(SOURCE_CSS.lines().count(), 953);
        assert_eq!(
            hex::encode(Sha256::digest(SOURCE_CSS.as_bytes())),
            SOURCE_CSS_SHA256
        );
    }

    #[test]
    fn responsive_and_fold_rules_match_the_stylesheet() {
        assert!(responsive_layout(760.0).wide_tree_layout);
        assert!(!responsive_layout(759.9).wide_tree_layout);
        assert!(responsive_layout(520.0).narrow_chrome);
        assert!(responsive_layout(380.0).very_narrow);
        assert!(responsive_layout(479.0).compact_thread_count);
        assert!(!responsive_layout(480.0).compact_thread_count);

        let level1 = toolbar_visibility(ToolbarFold::PluginsAndViews);
        assert!(!level1.plugins && !level1.view_controls && level1.refresh);
        let level2 = toolbar_visibility(ToolbarFold::TestsAndLens);
        assert!(!level2.tests && level2.progress_compact_label);
        let level3 = toolbar_visibility(ToolbarFold::Refresh);
        assert!(!level3.refresh && level3.files_slot_may_shrink);
    }

    #[test]
    fn numeric_geometry_comes_from_the_oracle() {
        assert_eq!(files_geometry(500.0).inset, 10.0);
        assert_eq!(files_geometry(380.0).inset, 6.0);
        assert_eq!(files_geometry(380.0).file_gap, 8.0);
        assert_eq!(DiffGrid::unreached_height(17), 374.0);
    }
}
