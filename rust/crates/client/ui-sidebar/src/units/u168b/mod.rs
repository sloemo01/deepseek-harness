//! Migration unit `u168b`: native sidebar shell, panel pins, locales, and scroll hand-off.
//!
//! The GPUI render adapter lives in [`view`]. Platform-neutral behavior lives in
//! [`pins`] and [`scroll`]; helper functions in this module carry the exact build
//! metadata, analytics-entry classification, collapse timing, and panel ordering
//! rules of the TypeScript shell.

pub mod locales;
pub mod pins;
pub mod plugin;
pub mod scroll;
pub mod view;

pub use pins::{FIXED_PANEL_ID, PanelPinSnapshot, PanelPins, create_panel_pins};
pub use plugin::{
    LayoutControls, PanelListRegistration, PanelMetadataStore, ProductAnalytics,
    SidebarInjectedCallbacks, SidebarRegistrationPlan, WorkspaceNavigation, menu_click,
    project_panel_metadata, registration_plan, sync_panel_metadata,
};
pub use scroll::{
    DRAG_EDGE_PX, DRAG_MAX_SPEED_PX_PER_MS, DRAG_MAX_STEP_MS, DRAG_STALE_MS, GESTURE_GAP_MS,
    ScrollHandoff, ScrollRect, ScrollSurface, WheelDeltaMode, WheelInput, WheelOutcome, at_end,
    create_scroll_handoff, drag_velocity, scroll_clamped, scroll_split, vertical_wheel_pixels,
};
pub use view::{
    Dispatch, SidebarAction, SidebarSlots, SidebarState, render_header_leading_controls,
    render_sidebar_root, t, t_fmt,
};

use crate::units::u168c::{SidebarAnalyticsEntry, SidebarPanelMetadata};

/// Wide-content unmount delay; matches the 150ms wide-content fade-out.
pub const COLLAPSE_SETTLE_MS: u64 = 150;
/// Settled rail width dictated by the layout column.
pub const RAIL_WIDTH_PX: f32 = 56.0;
/// Expanded default used when no restored width is available.
pub const DEFAULT_WIDTH_PX: f32 = 260.0;

/// Format complete-build metadata for the local brand badge.
///
/// Missing `DSH_CLIENT_VERSION` suppresses the badge entirely; missing commit or
/// dirty fields omit only their suffixes. Empty strings remain present values,
/// matching `process.env` semantics.
pub fn local_build_version() -> Option<String> {
    let version = std::env::var("DSH_CLIENT_VERSION").ok()?;
    Some(format_local_build_version(
        &version,
        std::env::var("DSH_CLIENT_COMMIT_HASH").ok().as_deref(),
        std::env::var("DSH_CLIENT_GIT_DIRTY").ok().as_deref() == Some("true"),
    ))
}

/// Pure form of the source string concatenation; empty environment values remain present.
pub fn format_local_build_version(version: &str, commit: Option<&str>, dirty: bool) -> String {
    let mut out = version.to_owned();
    if let Some(commit) = commit {
        out.push('-');
        out.push_str(commit);
    }
    if dirty {
        out.push_str("-dirty");
    }
    out
}

/// Analytics category of an official panel; other panels are never reported.
pub fn official_entry(id: &str) -> Option<SidebarAnalyticsEntry> {
    if id == "plugins" {
        Some(SidebarAnalyticsEntry::Plugin)
    } else if id == "schedules" {
        Some(SidebarAnalyticsEntry::Cron)
    } else {
        None
    }
}

/// Sort panel registrations ascending by `order`; Rust's stable sort preserves
/// registration order for ties exactly as the TypeScript array sort does in the
/// shipped runtimes.
pub fn sort_panel_metadata(mut panels: Vec<SidebarPanelMetadata>) -> Vec<SidebarPanelMetadata> {
    panels.sort_by_key(|panel| panel.order);
    panels
}

/// Reference/content equality guard used before republishing panel metadata.
pub fn panel_metadata_equal(
    previous: &[SidebarPanelMetadata],
    next: &[SidebarPanelMetadata],
) -> bool {
    previous.len() == next.len()
        && previous
            .iter()
            .zip(next)
            .all(|(a, b)| a.id == b.id && a.order == b.order && a.label == b.label)
}

/// Effective wide/rail phase of the shell.
///
/// `drawer` always presents wide content. During a live non-drawer collapse the
/// frozen wide content remains mounted for [`COLLAPSE_SETTLE_MS`], which the
/// `settled` input represents; a cold collapsed start passes `settled = true`.
pub fn effective_wide(
    collapsed: bool,
    drawer: bool,
    settled: bool,
    windows_titlebar: bool,
) -> bool {
    drawer
        || if windows_titlebar {
            !collapsed
        } else {
            !collapsed || !settled
        }
}

/// The region's `expandSidebar` request is clamped to the collapsed state.
pub fn should_expand_sidebar(collapsed: bool) -> bool {
    collapsed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u168c::SidebarPanelMetadata;

    #[test]
    fn official_entries_are_exact() {
        assert_eq!(
            official_entry("plugins"),
            Some(SidebarAnalyticsEntry::Plugin)
        );
        assert_eq!(
            official_entry("schedules"),
            Some(SidebarAnalyticsEntry::Cron)
        );
        assert_eq!(official_entry("notes"), None);
    }

    #[test]
    fn panel_sort_is_stable_for_equal_order() {
        let panel = |id: &str, order: i32| SidebarPanelMetadata {
            id: id.into(),
            order,
            label: id.into(),
        };
        let sorted = sort_panel_metadata(vec![panel("b", 1), panel("a", 0), panel("c", 1)]);
        assert_eq!(
            sorted.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "b", "c"]
        );
    }

    #[test]
    fn local_build_format_preserves_empty_present_values() {
        assert_eq!(format_local_build_version("1.0", None, false), "1.0");
        assert_eq!(
            format_local_build_version("1.0", Some("abc"), false),
            "1.0-abc"
        );
        assert_eq!(
            format_local_build_version("1.0", Some("abc"), true),
            "1.0-abc-dirty"
        );
        assert_eq!(format_local_build_version("", Some(""), true), "--dirty");
    }

    #[test]
    fn effective_wide_models_crossfade_and_windows_titlebar() {
        assert!(effective_wide(false, false, false, false));
        assert!(effective_wide(true, false, false, false));
        assert!(!effective_wide(true, false, true, false));
        assert!(!effective_wide(true, false, false, true));
        assert!(effective_wide(true, true, true, false));
    }
}
