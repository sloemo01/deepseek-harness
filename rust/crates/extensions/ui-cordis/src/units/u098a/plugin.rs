//! Plugin-level constants and composition description.
//!
//! Cordis/slot registration itself is an integration boundary owned by the
//! application composition crates. This module keeps the exact contributed
//! surface deterministic and inspectable without pretending that this isolated
//! unit can mutate that external registry by itself.

/// Host plugin body — no host-side behavior for this surface plugin.
pub fn apply() {}

/// Locale namespace contributed by the client plugin.
pub const LOCALE_NAMESPACE: &str = super::locales::NS;

/// Required services in the TypeScript composition order.
pub const INJECT: [&str; 5] = [
    "slots",
    "locale",
    "remote",
    "remote.dynamicCordisRunner",
    "dynamicCordisRunner",
];

/// Sidebar panel contribution identity.
pub const SIDEBAR_PANEL_ID: &str = "cordis-panel";
/// Tool-card keys owned by this plugin.
pub const TOOL_CARD_KEYS: [&str; 4] = [
    "cordis_define",
    "cordis_run",
    "cordis_stop",
    "cordis_undefine",
];

/// Remote announcements that cause an inventory refresh.
pub const INVENTORY_REFRESH_EVENTS: [&str; 4] = [
    "cordis/dynamic-package",
    "cordis/dynamic-retract",
    "cordis/request-run-resolved",
    "connection/reset",
];
