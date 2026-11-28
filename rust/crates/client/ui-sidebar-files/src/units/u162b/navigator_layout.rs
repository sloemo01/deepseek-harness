//! Width rules shared by the navigator drawing and its native row observer.

/// A default 260px tree leaves less than 140px beside it below this row width.
pub const FILL_BELOW: f64 = 400.0;

/// Matches the right Sidebar's fullscreen viewport and `FilesBody.module.css`.
pub const FULLSCREEN_QUERY: &str = "(width < 768px)";

/// Native viewport inputs corresponding to the CSS media query. GPUI supplies
/// logical pixel width directly rather than evaluating a CSS string.
pub fn fullscreen_viewport(width: f64) -> bool {
    width < 768.0
}
