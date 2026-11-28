//! Public right-sidebar contract values ported from `contract/seed.ts` and
//! `contract/slots.ts`.
//!
//! Navigation params are JSON-shaped: TypeScript's declaration-merged maps are
//! a compile-time plugin extension mechanism, while the runtime contract passes
//! the opener's value through unchanged.

use std::rc::Rc;

use dsh_client_ui_dockkit::units::u128a::{PaneId, TabId, TabRecord};
use dsh_ui_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::serde_json::Value;

use super::registry::SidebarRightTabRegistry;
use super::tab_domain::AbortSignal;

/// Parameters accompanying a resource open.
pub type SidebarRightResourceParams = Option<Value>;
/// Parameters accompanying a page-kind open.
pub type SidebarRightTabParams = Option<Value>;
/// Parameters visible to a tab body.
pub type SidebarRightNavigationParams = Option<Value>;

/// One pane's initial page, resolved from the current registered guide entries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarRightSeed {
    pub kind: String,
    pub title: String,
}

/// The guide tab's kind.
pub const GUIDE_KIND: &str = "guide";

/// Resolve the default page from the registered entry count.
///
/// The sole contributed entry becomes the default page; zero or multiple
/// entries select the shipped guide. A selected kind with no registered type is
/// a wiring error and fails loud with the oracle's message.
pub fn default_seed(tabs: &SidebarRightTabRegistry) -> Result<SidebarRightSeed, String> {
    let guide = tabs.guide();
    let single = guide.len() == 1;
    let kind = if single {
        guide[0].kind.clone()
    } else {
        GUIDE_KIND.into()
    };
    let definition = tabs
        .get(&kind)
        .ok_or_else(|| format!("sidebarRight: default tab kind \"{kind}\" is not registered"))?;
    Ok(SidebarRightSeed {
        kind: kind.clone(),
        title: (definition.title)(&page_address(&kind)),
    })
}

/// The address a page tab is recorded under: `sidebar://<kind>`.
pub fn page_address(kind: &str) -> String {
    format!("sidebar://{kind}")
}

/// Reserved address prefix for a window's transient content of one kind.
pub fn content_prefix(kind: &str) -> String {
    format!("{}/content/", page_address(kind))
}

/// Whether `openContent` owns this occurrence's window-local content.
pub fn is_content_tab(tab: &TabRecord) -> bool {
    tab.content_id.starts_with(&content_prefix(&tab.kind))
}

/// Where a tab was last navigated to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarRightTabNavigation {
    /// The address opened; for a tab record this is its `content_id`.
    pub address: String,
    /// The opener's params, or `None` when it gave none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: SidebarRightNavigationParams,
    /// Incremented on every navigation to this tab; zero for seeded/restored records.
    pub revision: u64,
}

/// The host a resource open settles in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SidebarRightDestination {
    Sidebar,
    Float,
}

/// Where an open from a tab lands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidebarRightTabPlacement {
    /// Land a new tab in this pane instead.
    pub pane_id: Option<PaneId>,
    /// Prefer a new pane for new content.
    pub prefer_new_pane: Option<bool>,
    /// Resource tabs reveal existing content by default; `false` permits duplicates.
    pub reveal_if_opened: Option<bool>,
    /// Land new content in this tab's place and close it when new content is opened.
    pub replace_tab: Option<bool>,
}

/// Placement passed on to the navigation controller after a tab's own context
/// is applied. Unlike the action-facing form, `replace_tab` carries the tab id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidebarRightPlacement {
    pub pane_id: Option<PaneId>,
    pub prefer_new_pane: Option<bool>,
    pub reveal_if_opened: Option<bool>,
    pub replace_tab: Option<TabId>,
}

/// Options accepted by a resource open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidebarRightOpenResourceOptions {
    pub placement: SidebarRightPlacement,
    pub params: SidebarRightResourceParams,
    pub destination: Option<SidebarRightDestination>,
}

/// Options accepted by a page-kind open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidebarRightOpenTabOptions {
    pub placement: SidebarRightPlacement,
    pub params: SidebarRightTabParams,
}

/// Options accepted by a tab action's resource open. Placement is relative to
/// the acting tab until the occurrence applies it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidebarRightTabOpenResourceOptions {
    pub placement: SidebarRightTabPlacement,
    pub params: SidebarRightResourceParams,
    pub destination: Option<SidebarRightDestination>,
}

/// Options accepted by a tab action's page open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidebarRightTabOpenTabOptions {
    pub placement: SidebarRightTabPlacement,
    pub params: SidebarRightTabParams,
}

pub type ActionCallback = Rc<dyn Fn()>;
pub type BindCommandsCallback = Rc<dyn Fn(SidebarRightTabCommands) -> ActionCallback>;
pub type OpenResourceCallback = Rc<dyn Fn(&str, SidebarRightTabOpenResourceOptions)>;
pub type OpenPageCallback = Rc<dyn Fn(&str, SidebarRightTabOpenTabOptions)>;

/// Page-owned operations registered for a mounted tab body.
#[derive(Clone, Default)]
pub struct SidebarRightTabCommands {
    /// Refresh this page through its existing resource owner.
    pub refresh: Option<ActionCallback>,
}

impl std::fmt::Debug for SidebarRightTabCommands {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SidebarRightTabCommands")
            .field("refresh", &self.refresh.as_ref().map(|_| "bound"))
            .finish()
    }
}

/// The actions one tab may take on itself; each acts on the session the tab is in.
#[derive(Clone)]
pub struct SidebarRightTabActions {
    pub bind_commands: BindCommandsCallback,
    pub open_resource: OpenResourceCallback,
    pub open_tab: OpenPageCallback,
    pub close: ActionCallback,
}

impl std::fmt::Debug for SidebarRightTabActions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SidebarRightTabActions")
            .finish_non_exhaustive()
    }
}

/// Effective refresh shortcut description. Keys/copy are owned by the shortcuts
/// package; this shape is the catalog information this package consumes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutCatalogEntry {
    pub id: String,
    pub keys: Vec<String>,
    pub aria: Option<String>,
}

/// Live information shared by a tab's body, title, and guide replacement.
#[derive(Clone, Debug)]
pub struct SidebarRightTabInfo {
    pub sidebar: SidebarInfo,
    pub panel: PanelInfo,
    pub tab: TabInfoRecord,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarInfo {
    pub expanded: bool,
    /// Presentation selected by manual mode or viewport width; preserved while collapsed.
    pub fullscreen: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelInfo {
    pub id: PaneId,
    /// Whether this pane is hosted in a floating panel rather than the docked sidebar.
    pub is_floating: bool,
}

#[derive(Clone, Debug)]
pub struct TabInfoRecord {
    pub id: TabId,
    pub kind: String,
    pub content_id: String,
    pub title: String,
    pub refresh_shortcut: Option<ShortcutCatalogEntry>,
    /// Only the foreground session is visible. Docked bodies require expansion
    /// and selection; expanded titles include inactive tabs. Floats survive collapse.
    pub visible: bool,
    pub navigation: SidebarRightTabNavigation,
    /// Aborted only when the record disappears or this plugin unloads.
    pub signal: AbortSignal,
    pub actions: SidebarRightTabActions,
}

/// Owner share of one tab-menu item occurrence.
#[derive(Clone, Debug)]
pub struct SidebarRightTabMenuOwnerProps {
    pub tab: TabRecord,
    pub dismiss: ActionCallback,
}

/// Resolved guide copy and entry identity supplied to a provider's card renderer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarRightGuideEntryOwnerProps {
    pub entry_id: String,
    pub kind: String,
    pub title: String,
    pub description: Option<String>,
}

/// One customizable guide card listed in the More menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarRightGuideActionEntry {
    /// Card id, `kind:entry id`.
    pub id: String,
    pub label: String,
    /// False while the card is unpinned from the guide.
    pub pinned: bool,
}

/// Owner share of the guide's More menu rows.
pub struct SidebarRightGuideActionsOwnerProps {
    /// Guide cards in registry order; cards of kind `files` are never listed.
    pub entries: Vec<SidebarRightGuideActionEntry>,
    pub on_open: Rc<dyn Fn(&str)>,
    pub on_pinned_change: Rc<dyn Fn(&str, bool)>,
    pub on_dismiss: ActionCallback,
}

impl std::fmt::Debug for SidebarRightGuideActionsOwnerProps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SidebarRightGuideActionsOwnerProps")
            .field("entries", &self.entries)
            .finish_non_exhaustive()
    }
}
