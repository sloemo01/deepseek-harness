//! Sidebar slot contract (`contract/slots.ts`).
//!
//! This module is the platform-neutral half of the shell contract: owner-prop
//! shapes, slot/factory names and kinds, injected callback semantics, and the
//! stable identities other sidebar features consume. GPUI hit-test and element
//! objects do not cross this boundary; `ScrollerTarget` is the narrow local
//! facade for the render adapter that binds the workspaces scroller.

use std::rc::Rc;
use std::sync::Arc;

/// Main-panel ids are opaque strings owned by `ui-layout`.
pub type MainPanelId = String;
/// Workspace ids are opaque strings owned by the workspace controller.
pub type WorkspaceId = String;
/// Render-adapter identity for the element bound as the section scroller.
///
/// The TypeScript contract passes an `HTMLElement` to a React ref callback.
/// Native renderers do not share DOM elements, so the adapter allocates one
/// opaque target identity per scroller and uses it when routing wheel/hit data
/// into `u168b::scroll`. Keeping the identity opaque is deliberate: business
/// logic never inspects or serializes it.
pub type ScrollerTarget = u64;

pub const LOCALE_NAMESPACE: &str = "sidebar";
pub const SIDEBAR_SLOT: &str = "sidebar";
pub const SHELL_LEADING_SLOT: &str = "shell.leading";
pub const PANEL_ICON_FACTORY: &str = "sidebar.panel.icon";
pub const PANEL_TRAILING_FACTORY: &str = "sidebar.panel.trailing";
pub const BRAND_MARK_SLOT: &str = "sidebar.brand.mark";
pub const BRAND_NAME_SLOT: &str = "sidebar.brand.name";
pub const TOGGLE_BADGE_SLOT: &str = "sidebar.toggle.badge";
pub const PANEL_LIST_SLOT: &str = "sidebar.panellist";
pub const PANEL_TRAILING_SLOT: &str = "sidebar.panellist.trailing";
pub const PANEL_ACTIONS_SLOT: &str = "sidebar.panellist.actions";
pub const WORKSPACES_SLOT: &str = "sidebar.workspaces";
pub const SETTINGS_SLOT: &str = "sidebar.settings";
pub const FOOTER_ACTION_SLOT: &str = "sidebar.footer.action";
pub const SESSION_ACTION_SLOT: &str = "sidebar.session.action";

/// Slot composition kinds declared by the sidebar shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SidebarSlotKind {
    Single,
    List,
    Hoc,
}

/// Declarative child-slot row, mirroring the TypeScript `children` object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SidebarSlotDeclaration {
    pub name: &'static str,
    pub kind: SidebarSlotKind,
    /// Every sidebar child is root-scoped in the source contract.
    pub root_scoped: bool,
    /// `sidebar.workspaces` is the only child carrying hookContext/inject.
    pub has_section_scroller_inject: bool,
}

/// Exact child declarations of the `sidebar` registration, in source order.
pub const SIDEBAR_CHILD_SLOTS: [SidebarSlotDeclaration; 8] = [
    SidebarSlotDeclaration {
        name: BRAND_MARK_SLOT,
        kind: SidebarSlotKind::Single,
        root_scoped: true,
        has_section_scroller_inject: false,
    },
    SidebarSlotDeclaration {
        name: BRAND_NAME_SLOT,
        kind: SidebarSlotKind::Single,
        root_scoped: true,
        has_section_scroller_inject: false,
    },
    SidebarSlotDeclaration {
        name: TOGGLE_BADGE_SLOT,
        kind: SidebarSlotKind::Single,
        root_scoped: true,
        has_section_scroller_inject: false,
    },
    SidebarSlotDeclaration {
        name: PANEL_ACTIONS_SLOT,
        kind: SidebarSlotKind::List,
        root_scoped: true,
        has_section_scroller_inject: false,
    },
    SidebarSlotDeclaration {
        name: WORKSPACES_SLOT,
        kind: SidebarSlotKind::Single,
        root_scoped: true,
        has_section_scroller_inject: true,
    },
    SidebarSlotDeclaration {
        name: SETTINGS_SLOT,
        kind: SidebarSlotKind::Single,
        root_scoped: true,
        has_section_scroller_inject: false,
    },
    SidebarSlotDeclaration {
        name: FOOTER_ACTION_SLOT,
        kind: SidebarSlotKind::List,
        root_scoped: true,
        has_section_scroller_inject: false,
    },
    SidebarSlotDeclaration {
        name: SESSION_ACTION_SLOT,
        kind: SidebarSlotKind::Hoc,
        root_scoped: true,
        has_section_scroller_inject: false,
    },
];

/// Reusable factory declaration (`registerFactory`) for panel icons/trailing content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SidebarFactoryDeclaration {
    pub name: &'static str,
    pub child: &'static str,
    pub child_kind: SidebarSlotKind,
    pub child_inline: bool,
}

pub const SIDEBAR_FACTORIES: [SidebarFactoryDeclaration; 2] = [
    SidebarFactoryDeclaration {
        name: PANEL_ICON_FACTORY,
        child: PANEL_LIST_SLOT,
        child_kind: SidebarSlotKind::List,
        child_inline: false,
    },
    SidebarFactoryDeclaration {
        name: PANEL_TRAILING_FACTORY,
        child: PANEL_TRAILING_SLOT,
        child_kind: SidebarSlotKind::List,
        child_inline: true,
    },
];

/// Geometry supplied to the sidebar brand-mark occupant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidebarBrandMarkOwnerProps {
    /// Requested square edge in pixels.
    pub size: f32,
}

/// Empty owner share for the sidebar brand-name occupant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SidebarBrandNameOwnerProps;

/// Icon presentation supplied by the global panel row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidebarPanelIconOwnerProps {
    /// Requested square edge in pixels.
    pub size: f32,
    /// Whether this panel is selected in the main column.
    pub active: bool,
}

/// Row state supplied to a panel's trailing content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarPanelTrailingOwnerProps {
    /// Whether the sidebar is expanded; the rail leaves room only for a compact mark.
    pub wide: bool,
    /// Whether this panel is selected in the main column.
    pub active: bool,
}

/// Serializable metadata for one active global panel list registration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarPanelMetadata {
    /// List id and matching main-panel key.
    pub id: MainPanelId,
    /// Ascending row order; ties retain registration order.
    pub order: i32,
    /// Row title and accessible name: resolved label, or the id when omitted.
    pub label: String,
}

/// One customizable panel launcher listed in the More menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarPanelActionEntry {
    pub id: String,
    pub label: String,
    /// False while the launcher is unpinned from the sidebar.
    pub pinned: bool,
    /// Whether this panel is selected, independently of its pin state.
    pub active: Option<bool>,
}

/// Owner share of the panel list's More menu rows.
#[derive(Clone)]
pub struct SidebarPanelActionsOwnerProps {
    /// Customizable panels in registration order; Plugins is never listed.
    pub entries: Vec<SidebarPanelActionEntry>,
    /// Open a panel without changing its pin state.
    pub on_open: Rc<dyn Fn(String)>,
    /// Show (`true`) or unpin (`false`) a panel launcher.
    pub on_pinned_change: Rc<dyn Fn(String, bool)>,
    /// Close the More menu.
    pub on_dismiss: Rc<dyn Fn()>,
}

/// Owner share of the browser hole — the only facts crossing the shell/region boundary.
#[derive(Clone)]
pub struct SidebarSectionOwnerProps {
    /// Shell fold-state output: wide renders the full browser, rail the icon column.
    pub wide: bool,
    /// Ensure the sidebar is visible; safe to call while already expanded.
    pub expand_sidebar: Rc<dyn Fn()>,
}

/// Sidebar viewport capability handed to the `sidebar.workspaces` occupant.
#[derive(Clone)]
pub struct SectionScroller {
    /// Bind (`Some`) or unbind (`None`) the occupant's own vertical scroller.
    pub bind_scroller_ref: Rc<dyn Fn(Option<ScrollerTarget>)>,
}

/// Bind the occupant to the sidebar viewport it renders in.
pub type UseSectionScroller = Rc<dyn Fn() -> SectionScroller>;

/// Effect disposer returned by observable subscriptions.
pub type Subscription = Box<dyn FnOnce()>;

/// Minimal observable-source facade matching the web store contract.
///
/// The web renderer wraps bare sources in framework hooks. GPUI integration
/// binds the same two operations directly; snapshot values must keep stable
/// identity until the fact changes.
#[derive(Clone)]
pub struct ObservableSnapshot<T> {
    get_snapshot: Arc<dyn Fn() -> T + Send + Sync>,
    subscribe: Arc<dyn Fn(Arc<dyn Fn() + Send + Sync>) -> Subscription + Send + Sync>,
}

impl<T> ObservableSnapshot<T> {
    pub fn new(
        get_snapshot: Arc<dyn Fn() -> T + Send + Sync>,
        subscribe: Arc<dyn Fn(Arc<dyn Fn() + Send + Sync>) -> Subscription + Send + Sync>,
    ) -> Self {
        Self {
            get_snapshot,
            subscribe,
        }
    }

    pub fn get_snapshot(&self) -> T {
        (self.get_snapshot)()
    }

    pub fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> Subscription {
        (self.subscribe)(listener)
    }
}

/// Viewport capability supplied with each `sidebar.workspaces` render.
#[derive(Clone)]
pub struct SidebarSectionHookContext {
    pub use_section_scroller: UseSectionScroller,
}

/// Hook factory surface injected into `sidebar.workspaces`.
///
/// The web factory receives renderer standard props before hookContext; those
/// props are unused by the source. This narrow facade therefore carries only
/// the context it actually reads.
#[derive(Clone)]
pub struct SidebarSectionInjected {
    pub section_scroller: Rc<dyn Fn(&SidebarSectionHookContext) -> UseSectionScroller>,
}

/// Exact source factory: ignore standard props and return the context's stable
/// `useSectionScroller` function unchanged.
pub fn sidebar_section_injected() -> SidebarSectionInjected {
    SidebarSectionInjected {
        section_scroller: Rc::new(|context| Rc::clone(&context.use_section_scroller)),
    }
}

/// Owner share of the sidebar settings seat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarSettingsOwnerProps {
    /// Whether the sidebar renders wide content (`false` = 56px rail).
    pub wide: bool,
}

/// Owner share of an action rendered beside Settings at the sidebar foot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarFooterActionOwnerProps {
    /// Whether the sidebar renders wide content (`false` = 56px rail).
    pub wide: bool,
}

/// Owner share of the New-session row's HOC layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarSessionActionOwnerProps {
    /// Whether the sidebar renders wide content (`false` = 56px rail).
    pub wide: bool,
}

/// Official analytics entry names allowed in `sidebar_menu_click`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SidebarAnalyticsEntry {
    Plugin,
    Cron,
    More,
    NewSession,
}

impl SidebarAnalyticsEntry {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plugin => "plugin",
            Self::Cron => "cron",
            Self::More => "more",
            Self::NewSession => "new_session",
        }
    }
}

/// Physical position of the clicked sidebar control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SidebarAnalyticsPosition {
    Sidebar,
    SidebarMore,
    Titlebar,
}

impl SidebarAnalyticsPosition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sidebar => "sidebar",
            Self::SidebarMore => "sidebar_more",
            Self::Titlebar => "titlebar",
        }
    }
}

/// Exact `ProductEventMap['sidebar_menu_click']` attribute shape used by this package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SidebarMenuClick {
    pub menu_name: SidebarAnalyticsEntry,
    pub position: Option<SidebarAnalyticsPosition>,
}

/// Catalog shortcut facts consumed by the sidebar chrome.
///
/// The complete shortcuts contract is owned by another migration unit; this
/// narrow row intentionally carries only the fields the sidebar reads (`id`,
/// `keys`, `aria`). No sidebar behavior depends on the remaining catalog data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarShortcutCatalogEntry {
    pub id: String,
    pub keys: Vec<String>,
    pub aria: Option<String>,
}

/// Private reactive sources bound to framework selector hooks in the browser.
#[derive(Clone)]
pub struct SidebarRootHooks {
    pub panels: ObservableSnapshot<Arc<Vec<SidebarPanelMetadata>>>,
    pub shortcuts: ObservableSnapshot<Arc<Vec<SidebarShortcutCatalogEntry>>>,
    /// Ids of unpinned panel launchers held in memory until plugin reload.
    pub entry_pins: ObservableSnapshot<Arc<Vec<String>>>,
    /// Whether `sidebar.panellist.actions` has registrations.
    pub entry_actions: ObservableSnapshot<bool>,
}

/// Registrant-private injected share. Callbacks retain the exact TypeScript semantics:
/// `select_panel` never itself reports analytics, `set_pinned` ignores Plugins, and
/// `track_entry_click` is a no-op when the optional product-analytics service is absent.
#[derive(Clone)]
pub struct SidebarRootInjected {
    /// Start a New Session, optionally in a chosen workspace.
    pub start_session: Rc<dyn Fn(Option<WorkspaceId>)>,
    /// Toggle the sidebar column through the layout service.
    pub toggle_sidebar: Rc<dyn Fn()>,
    /// Select the global panel addressed by a sidebar row.
    pub select_panel: Rc<dyn Fn(MainPanelId)>,
    /// Show or unpin one panel launcher; Plugins is ignored by the pin store.
    pub set_pinned: Rc<dyn Fn(String, bool)>,
    /// Record activation of an official navigation control.
    pub track_entry_click: Rc<dyn Fn(SidebarMenuClick)>,
    /// Private reactive sources the renderer binds as selector hooks.
    pub hooks: SidebarRootHooks,
}

/// Service names required by the browser plugin (`export const inject`).
pub const INJECT: [&str; 5] = ["slots", "layout", "uiWorkspace", "locale", "shortcuts"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_slot_declarations_match_source_order_and_kinds() {
        let rows: Vec<_> = SIDEBAR_CHILD_SLOTS
            .iter()
            .map(|row| (row.name, row.kind, row.has_section_scroller_inject))
            .collect();
        assert_eq!(
            rows,
            vec![
                (BRAND_MARK_SLOT, SidebarSlotKind::Single, false),
                (BRAND_NAME_SLOT, SidebarSlotKind::Single, false),
                (TOGGLE_BADGE_SLOT, SidebarSlotKind::Single, false),
                (PANEL_ACTIONS_SLOT, SidebarSlotKind::List, false),
                (WORKSPACES_SLOT, SidebarSlotKind::Single, true),
                (SETTINGS_SLOT, SidebarSlotKind::Single, false),
                (FOOTER_ACTION_SLOT, SidebarSlotKind::List, false),
                (SESSION_ACTION_SLOT, SidebarSlotKind::Hoc, false),
            ]
        );
    }

    #[test]
    fn factory_declarations_match_panel_icon_and_trailing_contract() {
        assert_eq!(SIDEBAR_FACTORIES[0].name, PANEL_ICON_FACTORY);
        assert_eq!(SIDEBAR_FACTORIES[0].child, PANEL_LIST_SLOT);
        assert!(!SIDEBAR_FACTORIES[0].child_inline);
        assert_eq!(SIDEBAR_FACTORIES[1].name, PANEL_TRAILING_FACTORY);
        assert_eq!(SIDEBAR_FACTORIES[1].child, PANEL_TRAILING_SLOT);
        assert!(SIDEBAR_FACTORIES[1].child_inline);
    }

    #[test]
    fn section_inject_returns_the_context_hook_unchanged() {
        let calls = Rc::new(std::cell::Cell::new(0_usize));
        let bind_calls = Rc::clone(&calls);
        let use_scroller: UseSectionScroller = Rc::new(move || {
            let bind_calls = Rc::clone(&bind_calls);
            SectionScroller {
                bind_scroller_ref: Rc::new(move |_| {
                    bind_calls.set(bind_calls.get() + 1);
                }),
            }
        });
        let context = SidebarSectionHookContext {
            use_section_scroller: use_scroller,
        };
        let injected = sidebar_section_injected();
        let first = (injected.section_scroller)(&context);
        let second = (injected.section_scroller)(&context);
        ((first)().bind_scroller_ref)(Some(1));
        ((second)().bind_scroller_ref)(Some(2));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn analytics_strings_match_wire_attributes() {
        assert_eq!(SidebarAnalyticsEntry::NewSession.as_str(), "new_session");
        assert_eq!(
            SidebarAnalyticsPosition::SidebarMore.as_str(),
            "sidebar_more"
        );
    }
}
