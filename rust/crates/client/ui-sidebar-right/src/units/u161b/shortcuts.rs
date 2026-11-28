//! Sidebar-owned command registrations and resolution policy.
//!
//! Native shortcut dispatch is an integration concern; this module owns the
//! command metadata and the exact availability decisions those registrations use.

use dsh_client_ui_dockkit::units::u128a::PaneId;

/// Keyboard binding in the shortcut catalog's normalized shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutBinding {
    pub code: &'static str,
    pub modifiers: &'static [&'static str],
}

/// One sidebar command's default bindings by runtime/platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarShortcutSpec {
    pub id: &'static str,
    pub aliases: &'static [&'static str],
    pub desktop: ShortcutBinding,
    pub web: ShortcutBinding,
    pub regions: &'static [&'static str],
    pub close_modals: bool,
}

const PRIMARY: &[&str] = &["primary"];
const PRIMARY_ALT: &[&str] = &["primary", "alt"];
const PRIMARY_SHIFT: &[&str] = &["primary", "shift"];
const REGIONS: &[&str] = &["page", "editable", "terminal"];

/// The five command registrations in declaration order.
pub fn sidebar_shortcut_specs() -> [SidebarShortcutSpec; 4] {
    [
        SidebarShortcutSpec {
            id: "sidebar.right.toggle",
            aliases: &["right sidebar", "toggle right panel"],
            desktop: ShortcutBinding {
                code: "KeyB",
                modifiers: PRIMARY_ALT,
            },
            web: ShortcutBinding {
                code: "KeyB",
                modifiers: PRIMARY_SHIFT,
            },
            regions: REGIONS,
            close_modals: false,
        },
        SidebarShortcutSpec {
            id: "pane.split",
            aliases: &["split", "panel"],
            desktop: ShortcutBinding {
                code: "Backslash",
                modifiers: PRIMARY,
            },
            web: ShortcutBinding {
                code: "Backslash",
                modifiers: PRIMARY,
            },
            regions: REGIONS,
            close_modals: false,
        },
        SidebarShortcutSpec {
            id: "pane.fullscreen.toggle",
            aliases: &["fullscreen", "panel"],
            desktop: ShortcutBinding {
                code: "Enter",
                modifiers: PRIMARY_ALT,
            },
            web: ShortcutBinding {
                code: "Enter",
                modifiers: PRIMARY_ALT,
            },
            regions: REGIONS,
            close_modals: false,
        },
        SidebarShortcutSpec {
            id: "page.close",
            aliases: &["close", "page"],
            desktop: ShortcutBinding {
                code: "KeyW",
                modifiers: PRIMARY,
            },
            web: ShortcutBinding {
                code: "KeyW",
                modifiers: PRIMARY_ALT,
            },
            regions: REGIONS,
            close_modals: true,
        },
    ]
}

/// Refresh is a separate command because web/macOS intentionally omits its web alt binding.
pub fn refresh_shortcut_spec() -> SidebarShortcutSpec {
    SidebarShortcutSpec {
        id: "page.refresh",
        aliases: &["refresh", "page"],
        desktop: ShortcutBinding {
            code: "KeyR",
            modifiers: PRIMARY,
        },
        web: ShortcutBinding {
            code: "KeyR",
            modifiers: PRIMARY_ALT,
        },
        regions: REGIONS,
        close_modals: false,
    }
}

/// Host placement of the command target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarTargetHost {
    Dock,
    Float,
}

/// Minimal current-target facts shortcut resolution needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarShortcutTarget {
    pub pane_id: PaneId,
    pub host: SidebarTargetHost,
    pub can_split: bool,
    pub split_block: Option<&'static str>,
    pub can_close: bool,
    pub has_refresh: bool,
    pub current: bool,
}

/// Resolution result matching the shortcut service's statuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShortcutResolution {
    Handled,
    Blocked(&'static str),
}

/// Split/fullscreen availability. `split_block` is already localized by the controller adapter.
pub fn split_like_availability(kind: &str, target: &SidebarShortcutTarget) -> ShortcutResolution {
    if kind == "split" {
        return match target.split_block {
            Some(reason) => ShortcutResolution::Blocked(match reason {
                "collapsed" => "command.collapsed",
                "float" => "command.float",
                "empty" => "command.empty",
                "budget" => "command.budget",
                "width" => "command.width",
                _ => "command.noFocus",
            }),
            None => ShortcutResolution::Handled,
        };
    }
    if target.host == SidebarTargetHost::Float {
        ShortcutResolution::Blocked("command.float")
    } else {
        ShortcutResolution::Handled
    }
}

/// Close behavior after modal routing has been handled by the native shortcut layer.
pub fn close_availability(
    target: Option<&SidebarShortcutTarget>,
    desktop: bool,
) -> ShortcutResolution {
    if let Some(target) = target {
        if target.can_close {
            return ShortcutResolution::Handled;
        }
    }
    if desktop {
        ShortcutResolution::Handled
    } else {
        ShortcutResolution::Blocked("command.noFocus")
    }
}

/// Refresh availability and stale-binding guard inputs.
pub fn refresh_availability(target: Option<&SidebarShortcutTarget>) -> ShortcutResolution {
    match target {
        Some(target) if target.has_refresh => ShortcutResolution::Handled,
        _ => ShortcutResolution::Blocked("command.noRefresh"),
    }
}
