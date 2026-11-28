//! Designer-authored guide glyph geometry and native fallback chrome.
//!
//! GPUI's SVG element consumes registered asset paths. These constants preserve
//! the exact oracle path data for asset registration while native inline use is
//! represented by precisely sized glyph frames.

/// Compass used by the Start page hero and tab title.
pub const GUIDE_COMPASS_SVG: &str = r#"<svg width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M8 14C11.3137 14 14 11.3137 14 8C14 4.68629 11.3137 2 8 2C4.68629 2 2 4.68629 2 8C2 11.3137 4.68629 14 8 14Z" stroke="currentColor"/><path d="M10.6101 5.39014L8.99014 8.99014L5.39014 10.6101L7.01014 7.01014L10.6101 5.39014Z" fill="currentColor"/></svg>"#;

/// Cube used by ordinary guide entry rows.
pub const GUIDE_ENTRY_SVG: &str = r#"<svg width="16" height="16" viewBox="0 0 16 16" fill="none"><path d="M7.99998 2.5L12.9 5.2V10.8L7.99998 13.5L3.09998 10.8V5.2L7.99998 2.5Z" stroke="currentColor" stroke-linejoin="round"/><path d="M3.09998 5.19995L7.99998 7.89995M7.99998 7.89995L12.9 5.19995M7.99998 7.89995V13.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;

/// Exact 22×22 designer more-action glyph.
pub const GUIDE_MORE_SVG: &str = r##"<svg width="22" height="22" viewBox="0 0 22 22" fill="none" xmlns="http://www.w3.org/2000/svg" stroke="#A6B2C7" stroke-width="1.38181"><path d="M5.45873 5.04102H7.90157C8.57615 5.04102 9.123 5.58787 9.123 6.26244V8.70528C9.123 9.37986 8.57615 9.92671 7.90157 9.92671H5.45873C4.78415 9.92671 4.2373 9.37986 4.2373 8.70528V6.26244C4.2373 5.58787 4.78415 5.04102 5.45873 5.04102Z"/><path d="M5.45873 12.9805H7.90157C8.57615 12.9805 9.123 13.5273 9.123 14.2019V16.6447C9.123 17.3193 8.57615 17.8662 7.90157 17.8662H5.45873C4.78415 17.8662 4.2373 17.3193 4.2373 16.6447V14.2019C4.2373 13.5273 4.78415 12.9805 5.45873 12.9805Z"/><path d="M13.3992 12.9805H15.842C16.5166 12.9805 17.0634 13.5273 17.0634 14.2019V16.6447C17.0634 17.3193 16.5166 17.8662 15.842 17.8662H13.3992C12.7246 17.8662 12.1777 17.3193 12.1777 16.6447V14.2019C12.1777 13.5273 12.7246 12.9805 13.3992 12.9805Z"/><path d="M15.0692 3.86523V6.91879M15.0692 6.91879V9.97235M15.0692 6.91879H12.0156M15.0692 6.91879H18.1227"/></svg>"##;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{div, px};

/// Sized glyph frame used until host asset registration supplies the SVG path.
pub fn glyph_frame(size: f32) -> impl IntoElement {
    div().flex_none().w(px(size)).h(px(size))
}
