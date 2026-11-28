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

/// Exact remote/local invalidation semantics implemented by `CordisClientRuntime`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InventoryInvalidation {
    /// `cordis/dynamic-package`: unconditional re-read.
    PackageAnnounced,
    /// `cordis/dynamic-retract`: unconditional re-read.
    PackageRetracted,
    /// `cordis/request-run`: re-read only when the requested Plugin is absent locally.
    ModelRunRequested,
    /// `cordis/request-run-resolved`: unconditional re-read.
    ModelRunResolved,
    /// `connection/reset`: discard generation/state, then re-read.
    ConnectionReset,
}

/// Exact registration shape for one keyed Tool card contribution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ToolCardRegistration {
    pub slot: &'static str,
    pub key: &'static str,
    pub locale: &'static str,
    pub declares_business_slot: bool,
}

pub const TOOL_CARD_SLOT: &str = "tool.call.toolview";
pub const SIDEBAR_FOOTER_SLOT: &str = "sidebar.footer.action";

pub const TOOL_CARD_REGISTRATIONS: [ToolCardRegistration; 4] = [
    ToolCardRegistration {
        slot: TOOL_CARD_SLOT,
        key: "cordis_define",
        locale: LOCALE_NAMESPACE,
        declares_business_slot: false,
    },
    ToolCardRegistration {
        slot: TOOL_CARD_SLOT,
        key: "cordis_run",
        locale: LOCALE_NAMESPACE,
        declares_business_slot: true,
    },
    ToolCardRegistration {
        slot: TOOL_CARD_SLOT,
        key: "cordis_stop",
        locale: LOCALE_NAMESPACE,
        declares_business_slot: false,
    },
    ToolCardRegistration {
        slot: TOOL_CARD_SLOT,
        key: "cordis_undefine",
        locale: LOCALE_NAMESPACE,
        declares_business_slot: false,
    },
];

impl InventoryInvalidation {
    /// Forward one composition event into the runtime with the source plugin's
    /// exact conditional/unconditional invalidation behavior.
    pub fn apply_to(
        self,
        runtime: &super::composition::CordisClientRuntime,
        request: Option<&super::events::DynamicCordisRunRequest>,
    ) {
        match self {
            Self::PackageAnnounced | Self::PackageRetracted => runtime.on_package_changed(),
            Self::ModelRunRequested => {
                if let Some(request) = request {
                    runtime.on_request_run(request);
                }
            }
            Self::ModelRunResolved => runtime.on_request_run_resolved(),
            Self::ConnectionReset => runtime.on_connection_reset(),
        }
    }
}
