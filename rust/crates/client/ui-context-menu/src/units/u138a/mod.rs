//! Target-scoped context menu population and action dispatch.

use std::{
    cell::Cell,
    collections::BTreeSet,
    rc::{Rc, Weak},
};

pub mod button;
pub mod controller;
pub mod feedback;
pub mod locales;
pub mod registry;
pub mod store;
pub mod trigger;
pub mod types;
mod view;

pub use button::{ContextMenuButton, ContextMenuButtonToggle};
pub use controller::{
    ABSENT_RESOLUTION_TIMEOUT_MS, ContextMenuController, ContextMenuControllerConfig, ContextMenus,
    GpuiForegroundSpawner, MenuNoticeAction, REPEATED_GESTURE_DISTANCE_PX, gpui_controller_config,
};
pub use feedback::{ContextMenuToast, ToastDone};
pub use registry::{
    CancelToken, LocalSpawner, MenuContribution, MenuContributionRegistration, MenuRegistry,
    MenuResolution, MenuResolve, MenuRuntime, RegistryError,
};
pub use store::{
    MENU_TRANSITION_DISMISS_MS, MENU_TRANSITION_ENTER_MS, MENU_TRANSITION_PREPARE_MS,
    MENU_TRANSITION_REPLACE_MS, MenuState, MenuStore, Notice, NoticeAction, Observable,
    SnapshotStore, Subscription, TOAST_FADE_MS, TOAST_HOLD_MS, create_menu_store,
};
pub use trigger::{
    ContextMenuBindings, ContextMenuGesture, ExternalEventNode, KeyboardGesture, TriggerActivation,
    TriggerRect, TriggerTarget, create_context_menu_bindings, is_context_menu_trigger,
};
pub use types::{
    ContextMenuConfig, ContextMenuIcon, ContextMenuTarget, MenuAction, MenuActionView, MenuEntry,
    MenuPoint, MenuRun, MenuRunFuture, MenuShortcut, ShortcutCatalogEntry, apply_host,
    encode_uri_component, menu_entries, menu_target_key, sync_fallible_run, sync_run,
};
pub mod overlay;

pub use overlay::ContextMenuOverlay;
pub use view::{Menu, MenuClosed, MenuExit, Renderers};

struct Provider {
    kind: String,
    id: String,
    order: i32,
    active: Cell<bool>,
}

pub struct Registration(Rc<Provider>);

impl Drop for Registration {
    fn drop(&mut self) {
        self.0.active.set(false);
    }
}

#[derive(Default)]
pub struct Registry {
    providers: Vec<Weak<Provider>>,
}

impl Drop for Registry {
    fn drop(&mut self) {
        for provider in self.providers.iter().filter_map(Weak::upgrade) {
            provider.active.set(false);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DuplicateContribution;

impl Registry {
    pub fn register(
        &mut self,
        kind: String,
        id: String,
        order: i32,
    ) -> Result<Registration, DuplicateContribution> {
        self.providers
            .retain(|provider| provider.strong_count() > 0);
        if self
            .providers
            .iter()
            .filter_map(Weak::upgrade)
            .any(|provider| provider.active.get() && provider.kind == kind && provider.id == id)
        {
            return Err(DuplicateContribution);
        }
        let provider = Rc::new(Provider {
            kind,
            id,
            order,
            active: Cell::new(true),
        });
        self.providers.push(Rc::downgrade(&provider));
        Ok(Registration(provider))
    }

    pub fn registered_kinds(&self) -> BTreeSet<String> {
        self.providers
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|provider| provider.active.get())
            .map(|provider| provider.kind.clone())
            .collect()
    }

    pub fn open<T, A>(&self, kind: &str, target: T) -> Occurrence<T, A> {
        let mut groups: Vec<_> = self
            .providers
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|provider| provider.active.get() && provider.kind == kind)
            .map(|provider| Group {
                provider,
                active_read: None,
                actions: Vec::new(),
            })
            .collect();
        groups.sort_by(|left, right| {
            left.provider
                .order
                .cmp(&right.provider.order)
                .then_with(|| left.provider.id.cmp(&right.provider.id))
        });
        Occurrence {
            target,
            groups,
            closed: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presentation {
    pub id: String,
    pub label: String,
    pub command_id: Option<String>,
    pub icon: Option<Icon>,
    pub disabled: bool,
    pub danger: bool,
    pub separator_before: bool,
    pub after_content: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    pub key: String,
    pub source: Option<String>,
}

pub struct Action<A> {
    pub view: Presentation,
    pub children: Option<Vec<Action<A>>>,
    pub run: Option<A>,
    pub failure_label: Option<String>,
}

/// Convert resolved source-contract actions into rows for the native [`Menu`].
/// The row-local run payload is the action's full encoded id; the owner passes it
/// back to [`MenuResolution::select`], whose registry decides whether a callback exists.
pub fn resolved_menu_actions(actions: &[types::MenuActionView]) -> Vec<Action<String>> {
    fn convert(action: &types::MenuActionView) -> Action<String> {
        let children = action
            .children
            .as_deref()
            .map(|children| children.iter().map(convert).collect::<Vec<_>>());
        let leaf = children.is_none();
        Action {
            view: Presentation {
                id: action.id.clone(),
                label: action.label.clone(),
                command_id: action.command_id.clone(),
                icon: action.icon.as_ref().map(|icon| Icon {
                    key: icon.key.clone(),
                    source: icon.src.clone(),
                }),
                disabled: action.disabled == Some(true),
                danger: action.danger == Some(true),
                separator_before: action.separator_before == Some(true),
                after_content: action.after_content == Some(true),
            },
            children,
            run: leaf.then(|| action.id.clone()),
            failure_label: None,
        }
    }
    let (primary, footer): (Vec<_>, Vec<_>) = actions
        .iter()
        .partition(|action| action.after_content != Some(true));
    primary.into_iter().chain(footer).map(convert).collect()
}

struct Group<A> {
    provider: Rc<Provider>,
    active_read: Option<Rc<()>>,
    actions: Vec<Action<A>>,
}

pub struct Occurrence<T, A> {
    target: T,
    groups: Vec<Group<A>>,
    closed: bool,
}

pub struct Read {
    group: usize,
    identity: Rc<()>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    Published,
    DuplicateAction,
    Failed,
    Stale,
}

pub struct Execution<A> {
    pub run: Option<A>,
    pub failure_label: Option<String>,
}

impl<T, A> Occurrence<T, A> {
    /// Create a self-contained occurrence around one already resolved action tree.
    /// This is the adapter used by embedded native menus fed by [`MenuResolution`].
    pub fn embedded(target: T, actions: Vec<Action<A>>) -> Self {
        Self {
            target,
            groups: vec![Group {
                provider: Rc::new(Provider {
                    kind: "embedded".into(),
                    id: "embedded".into(),
                    order: 0,
                    active: Cell::new(true),
                }),
                active_read: None,
                actions,
            }],
            closed: false,
        }
    }

    /// Replace the embedded occurrence's published rows after a reactive resolution update.
    pub fn replace_embedded_actions(&mut self, actions: Vec<Action<A>>) {
        if !self.closed && self.groups.len() == 1 {
            self.groups[0].actions = actions;
        }
    }

    pub fn target(&self) -> &T {
        &self.target
    }

    pub fn providers(&self) -> impl Iterator<Item = &str> {
        self.groups
            .iter()
            .filter(|group| !self.closed && group.provider.active.get())
            .map(|group| group.provider.id.as_str())
    }

    pub fn prepare(&mut self, id: &str, asynchronous: bool) -> Option<Read> {
        if self.closed {
            return None;
        }
        let group = self
            .groups
            .iter()
            .position(|group| group.provider.id == id && group.provider.active.get())?;
        let identity = Rc::new(());
        let entry = &mut self.groups[group];
        if asynchronous {
            entry.actions.clear();
        }
        entry.active_read = Some(identity.clone());
        Some(Read { group, identity })
    }

    pub fn read_is_current(&self, read: &Read) -> bool {
        !self.closed
            && self.groups.get(read.group).is_some_and(|group| {
                group.provider.active.get()
                    && group
                        .active_read
                        .as_ref()
                        .is_some_and(|id| Rc::ptr_eq(id, &read.identity))
            })
    }

    pub fn settle(&mut self, read: Read, actions: Option<Vec<Action<A>>>) -> Settled {
        if !self.read_is_current(&read) {
            return Settled::Stale;
        }
        let group = &mut self.groups[read.group];
        group.active_read = None;
        if let Some(actions) = actions {
            if unique(&actions) {
                group.actions = actions;
                return Settled::Published;
            }
            group.actions.clear();
            return Settled::DuplicateAction;
        }
        group.actions.clear();
        Settled::Failed
    }

    pub fn ready(&self) -> bool {
        self.closed
            || self
                .groups
                .iter()
                .all(|group| !group.provider.active.get() || group.active_read.is_none())
    }

    pub fn actions(&self) -> impl Iterator<Item = (&str, &[Action<A>])> {
        self.groups
            .iter()
            .filter(|group| !self.closed && group.provider.active.get())
            .map(|group| (group.provider.id.as_str(), group.actions.as_slice()))
    }

    pub fn select(&mut self, provider: &str, path: &[&str]) -> Option<Execution<A>> {
        if self.closed {
            return None;
        }
        let group = self
            .groups
            .iter_mut()
            .find(|group| group.provider.active.get() && group.provider.id == provider)?;
        let (leaf, parents) = path.split_last()?;
        let mut actions = &mut group.actions;
        for id in parents {
            let parent = actions
                .iter_mut()
                .find(|action| action.view.id == *id && !action.view.disabled)?;
            actions = parent.children.as_mut()?;
        }
        let leaf = actions.iter_mut().find(|action| action.view.id == *leaf)?;
        if leaf.children.is_some() || leaf.view.disabled {
            return None;
        }
        let execution = Execution {
            run: leaf.run.take(),
            failure_label: leaf.failure_label.take(),
        };
        self.close();
        Some(execution)
    }

    pub fn close(&mut self) {
        self.closed = true;
        self.groups.clear();
    }
}

fn unique<A>(actions: &[Action<A>]) -> bool {
    let mut siblings = BTreeSet::new();
    actions.iter().all(|action| {
        siblings.insert(&action.view.id) && action.children.as_deref().is_none_or(unique)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, run: u8) -> Action<u8> {
        Action {
            view: Presentation {
                id: id.into(),
                label: id.into(),
                command_id: None,
                icon: None,
                disabled: false,
                danger: false,
                separator_before: false,
                after_content: false,
            },
            children: None,
            run: Some(run),
            failure_label: None,
        }
    }

    #[test]
    fn opening_captures_registrations_and_withdrawal_revokes_published_actions() {
        let mut registry = Registry::default();
        let old = registry.register("file".into(), "open".into(), 0).unwrap();
        let mut menu = registry.open("file", "captured.rs");
        let read = menu.prepare("open", false).unwrap();
        assert_eq!(
            menu.settle(read, Some(vec![item("edit", 1)])),
            Settled::Published
        );
        drop(old);
        let _new = registry.register("file".into(), "open".into(), 0).unwrap();
        assert_eq!(menu.target(), &"captured.rs");
        assert!(menu.select("open", &["edit"]).is_none());
        assert_eq!(menu.actions().count(), 0);
        assert_eq!(registry.open::<_, u8>("file", "").providers().count(), 1);
    }

    #[test]
    fn resolution_is_ordered_and_stale_or_duplicate_actions_cannot_execute() {
        let mut registry = Registry::default();
        let _later = registry.register("file".into(), "later".into(), 2).unwrap();
        let _first = registry.register("file".into(), "first".into(), 1).unwrap();
        let mut menu = registry.open("file", ());
        assert_eq!(menu.providers().collect::<Vec<_>>(), ["first", "later"]);
        let stale = menu.prepare("first", true).unwrap();
        let read = menu.prepare("first", true).unwrap();
        assert_eq!(
            menu.settle(stale, Some(vec![item("edit", 0)])),
            Settled::Stale
        );
        assert_eq!(
            menu.settle(read, Some(vec![item("edit", 0), item("edit", 1)])),
            Settled::DuplicateAction
        );
        assert!(menu.select("first", &["edit"]).is_none());
        let read = menu.prepare("later", false).unwrap();
        let mut submenu = item("submenu", 9);
        submenu.children = Some(vec![item("edit", 2)]);
        assert_eq!(menu.settle(read, Some(vec![submenu])), Settled::Published);
        assert!(menu.ready());
        assert!(menu.select("later", &["submenu"]).is_none());
        assert_eq!(
            menu.select("later", &["submenu", "edit"]).unwrap().run,
            Some(2)
        );
        assert!(menu.select("later", &["submenu", "edit"]).is_none());
    }

    #[test]
    fn disabled_parent_revokes_its_entire_submenu() {
        let mut registry = Registry::default();
        let _provider = registry
            .register("file".into(), "actions".into(), 0)
            .unwrap();
        let mut menu = registry.open("file", ());
        let mut parent = item("parent", 0);
        parent.view.disabled = true;
        parent.children = Some(vec![item("child", 1)]);
        let read = menu.prepare("actions", false).unwrap();
        assert_eq!(menu.settle(read, Some(vec![parent])), Settled::Published);
        assert!(menu.select("actions", &["parent", "child"]).is_none());
        assert_eq!(menu.actions().count(), 1);
    }
    #[test]
    fn resolved_actions_partition_footer_rows_and_preserve_encoded_selection_ids() {
        let items = vec![
            types::MenuActionView {
                id: "provider/pinned".into(),
                label: "Pinned".into(),
                after_content: Some(true),
                ..Default::default()
            },
            types::MenuActionView {
                id: "provider/main".into(),
                label: "Main".into(),
                ..Default::default()
            },
        ];
        let converted = resolved_menu_actions(&items);
        assert_eq!(converted[0].view.id, "provider/main");
        assert_eq!(converted[0].run.as_deref(), Some("provider/main"));
        assert_eq!(converted[1].view.id, "provider/pinned");
        assert!(converted[1].view.after_content);
    }
}
