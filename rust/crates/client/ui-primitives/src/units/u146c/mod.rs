//! Migration unit `u146c` for `packages/client/ui-primitives`.
//!
//! The shared token-styled atom set (Button, Checkbox, Pill, Tag, Input,
//! SearchField, ShortcutKeys, PathLabel, FoldToggle, ImagePreview,
//! UserMessageBubble, JsonBlock), the native single-line editing seat, fixed
//! artwork, file-drag presentation contracts, and the platform-neutral logic
//! modules (byte/time/list-cap formatting, file links, Windows path
//! destinations, local-image recovery, overlay geometry, composition/focus/
//! clipboard state machines) transcribed from the oracle package.
//!
//! Cross-lane facades defined here (each documented at its declaration):
//! - [`artwork::UiPrimitivesAssets`]: the shell chains this asset source beside
//!   `DshAssets` for fixed-palette SVGs.
//! - [`drag::ImageDragSession`]: drag-lifecycle facade for `image-drag.ts`
//!   (unit u131b).
//! - [`atoms::path_parts`]: the lane-local port of
//!   `@deepseek-ai/dsh-util-workspace-path`'s `pathPartsOf` until that crate's
//!   migration lands.

pub mod artwork;
pub mod atoms;
pub mod drag;
pub mod file_link;
pub mod input_state;
pub mod layout;
pub mod styles;
pub mod text;
pub mod text_input;

pub use artwork::{
    CODE_FILE_ICON_ID_TOKEN, FISH_LOGO_PATH, FISH_LOGO_VIEWBOX, GUIDE_ARTWORK_BROWSER_ASSET,
    GUIDE_ARTWORK_BROWSER_SVG, GUIDE_ARTWORK_FILES_ASSET, GUIDE_ARTWORK_FILES_SVG,
    UiPrimitivesAssets, code_file_icon_document, code_icon_instance_id, guide_artwork_browser,
    guide_artwork_files, instantiate_code_file_artwork,
};
pub use atoms::{
    ButtonSize, ButtonVariant, FoldToggleLabels, ImagePreviewLabels, ImagePreviewState,
    JSON_BLOCK_MAX_CHARS, TagTone, button, checkbox, fold_toggle, image_preview, input, json_block,
    json_block_body, path_clipped, path_label, path_parts, pill, search_field, shortcut_keys, tag,
    user_message_bubble,
};
pub use drag::{
    DragFileName, FileDragActions, FileDragContent, FileDragSource, ImageDragSession,
    PreparedFileDrag, SharedFileDragActions,
};
pub use file_link::{
    FileLink, is_explicit_file_path, is_windows_path, parse_file_link, parse_local_image_reference,
    windows_destination_url,
};
pub use input_state::{
    AutomaticFocus, ClipboardCopy, CompositionEvent, CompositionGuard, CopyOutcome,
    NAVIGATION_KEYS, is_mobile_device,
};
pub use layout::{
    ANCHORED_OVERLAY_MARGIN, ClientRect, DocumentZoomLabels, FrameClearance, SUBMENU_GAP,
    SUBMENU_MARGIN, anchored_max_height, dismisses_on_outside_pointer, document_zoom,
    overlay_top_margin, pointer_inside, submenu_needs_page,
};
pub use text::{
    HeadTailCap, RelativeTime, RelativeTimeUnit, file_size_text, format_quote_text, head_tail_cap,
    relative_time,
};
pub use text_input::{
    TextInput, TextInputElement, TextInputEvent, single_line, text_input_mouse_handlers,
};

/// Whether the client runs in the macOS desktop shell (`darwin-desktop.ts`).
///
/// The Electron preload's `data-platform="darwin"` mark is the native build's
/// target platform: only the macOS shell draws the hiddenInset titlebar
/// layout variants.
pub fn is_darwin_desktop() -> bool {
    cfg!(target_os = "macos")
}

/// Filename-to-grammar selection for source views (`code-highlighting.ts`).
///
/// The extension table and language selector are owned by
/// `dsh-util-code-language`, shared with the Host read card; the lazy
/// grammar highlighting engine itself is owned by unit u133b
/// (`markdown/highlight.ts`). Callers pass the selected language into that
/// engine's highlight session.
pub mod code_highlighting {
    pub use dsh_util_code_language::units::u073c::language_for_path;
}

#[cfg(test)]
mod tests {
    #[test]
    fn darwin_desktop_matches_the_target_platform() {
        assert_eq!(super::is_darwin_desktop(), cfg!(target_os = "macos"));
    }
}
