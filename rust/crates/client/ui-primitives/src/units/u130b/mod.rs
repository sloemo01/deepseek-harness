//! Segmented controls, site/web cards, layer models, and primitive export surface.

pub mod menu_modal;
pub mod segmented_control;
pub mod site_glyph;
pub mod web_block;

/// `icons/artwork.ts` is represented centrally in `dsh-ui-prelude`; these
/// re-exports preserve the primitive package compatibility surface without
/// duplicating generated artwork data in this unit.
pub mod artwork {
    pub use dsh_ui_prelude::icons::{
        ICON_ARTWORK, ICON_MEDIUM_STROKE, ICON_REGULAR_STROKE, IconWeight, artwork, icon,
    };
}

pub use menu_modal::*;
pub use segmented_control::*;
pub use site_glyph::*;
pub use web_block::*;

/// Compatibility facade corresponding to `components/index.ts` for the pieces
/// implemented in units `u130a` and `u130b`. Neighboring primitive families are
/// exported from their owning units rather than being reimplemented here.
pub mod index {
    pub use crate::units::u130a::{
        AnimatedRowsModel, DetailDocumentLabels, DetailDocumentState, DetailDocumentView,
        DiffBlockLabels, DiffBlockView, DiffHunk, DiffRow, DiffRowKind, DisclosureRowProps,
        DisclosureRowView, LinkIconKind, PermissionIconKind, QuotePreviewModel, QuotePreviewView,
        ReadBlockLabels, ReadBlockLine, ReadBlockView, classify_link_path, content_lines,
        diff_copy_text, diff_totals, link_icon, link_icon_for_path, local_hunks, permission_icon,
        permission_icon_label, project_read_rows, read_gutter_digits, read_raw_text,
    };
    pub use crate::units::u130b::{
        LayerKind, ModalLayerModel, Rect, SegmentedControlView, SegmentedOption, SubmenuState,
        WebBlockContent, WebBlockLabels, WebBlockView, WebFetchStatus, WebResult,
        classify_segmented_key, first_enabled, hostname_matches, is_safe_web_url, last_enabled,
        ordinal, result_domain, result_meta, site_glyph, site_glyph_key, uniform_indicator,
        unique_site_mark_count, walk_option,
    };
}
