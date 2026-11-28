//! More-menu row projection and region-specific commands.

mod copy;
pub mod plugin;
mod store;
mod view;

pub use plugin::{
    CREATOR_PRESET, EntryCustomizationDeps, EntryCustomizationPlugin, EntryMenuHooks,
    EntryMenuInjected, EntryMenuSurface, FixedEntryCopy, INJECT, LOCALE_NAMESPACE,
    MORE_MENU_ITEM_CLICK, REGISTRATION_ID, SlotRegistration, host_apply,
};
pub use store::{Disposer, SnapshotStore};
pub use view::{
    EntryFocusHandles, EntryFocusLookup, EntryIcon, EntryIconRequest, EntryMenuFocusHandles,
    MenuAction, creator_prompt, menu_content, menu_content_with_focus,
    menu_content_with_hover_capability, pin_accessibility_label,
};

/// Exact namespace dictionary lookup, without fallback.
pub fn localized_message(locale: dsh_ui_prelude::Locale, key: &str) -> Option<&'static str> {
    copy::lookup(locale, key)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Sidebar,
    Conversation,
    Rightbar,
}

impl Region {
    pub fn slot(self) -> &'static str {
        match self {
            Self::Sidebar => "sidebar.panellist.actions",
            Self::Conversation => "conversation.session.header.views.actions",
            Self::Rightbar => "sidebar.right.tab.guide.actions",
        }
    }

    pub fn analytics(self) -> &'static str {
        match self {
            Self::Sidebar => "sidebar",
            Self::Conversation => "conversation",
            Self::Rightbar => "rightbar",
        }
    }

    pub fn prompt_key(self) -> &'static str {
        match self {
            Self::Sidebar => "createPrompt.sidebar",
            Self::Conversation => "createPrompt.conversation",
            Self::Rightbar => "createPrompt.rightbar",
        }
    }
}

pub struct Entry<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub pinned: bool,
    pub active: bool,
}

pub enum Row<'a> {
    Entry { entry: &'a Entry<'a>, can_pin: bool },
    Browse { separator_before: bool },
    Create { separator_before: bool },
}

pub fn rows<'a>(region: Region, entries: &'a [Entry<'a>], browsable: bool) -> Vec<Row<'a>> {
    let mut rows: Vec<_> = entries
        .iter()
        .filter(|entry| match region {
            Region::Sidebar => !entry.pinned,
            Region::Conversation => true,
            Region::Rightbar => false,
        })
        .map(|entry| Row::Entry {
            entry,
            can_pin: region == Region::Sidebar,
        })
        .collect();
    let populated = !rows.is_empty();
    if browsable {
        rows.push(Row::Browse {
            separator_before: populated,
        });
    }
    rows.push(Row::Create {
        separator_before: populated && !browsable,
    });
    rows
}

/// Owner callbacks consumed by `EntryMenuContent`. `browse_plugins` and
/// `create_plugin` are the complete injected callbacks, so analytics and the
/// Workspace request belong to their implementation rather than to row selection.
pub trait MenuHost {
    fn dismiss(&mut self);
    fn open(&mut self, id: &str);
    fn pinned_change(&mut self, id: &str, pinned: bool);
    fn browse_plugins(&mut self);
    fn create_plugin(&mut self);
}

#[derive(Clone, Copy)]
pub enum Action<'a> {
    Open(&'a str),
    Pin(&'a str),
    Browse,
    Create,
}

/// Row activation ordering shared by click and keyboard selection: every row
/// dismisses its owner menu before invoking the row's callback. The pin action
/// always pins (`onPinnedChange(id, true)`); it never navigates or toggles off.
pub fn select(host: &mut impl MenuHost, _region: Region, action: Action<'_>) {
    host.dismiss();
    match action {
        Action::Open(id) => host.open(id),
        Action::Pin(id) => host.pinned_change(id, true),
        Action::Browse => host.browse_plugins(),
        Action::Create => host.create_plugin(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host {
        events: Vec<String>,
    }

    impl MenuHost for Host {
        fn dismiss(&mut self) {
            self.events.push("dismiss".into());
        }
        fn open(&mut self, id: &str) {
            self.events.push(format!("open:{id}"));
        }
        fn pinned_change(&mut self, id: &str, pinned: bool) {
            self.events.push(format!("pinned:{id}:{pinned}"));
        }
        fn browse_plugins(&mut self) {
            self.events.push("browse".into());
        }
        fn create_plugin(&mut self) {
            self.events.push("create".into());
        }
    }

    #[test]
    fn selection_dismisses_before_the_region_callback_and_pinning_is_explicit() {
        for (action, tail) in [
            (Action::Open("notes"), "open:notes"),
            (Action::Pin("notes"), "pinned:notes:true"),
            (Action::Browse, "browse"),
            (Action::Create, "create"),
        ] {
            let mut host = Host { events: Vec::new() };
            select(&mut host, Region::Sidebar, action);
            assert_eq!(host.events, ["dismiss".to_owned(), tail.to_owned()]);
        }
    }

    #[test]
    fn regions_filter_the_owner_entries_and_separate_the_first_footer_row_only() {
        let entries = [
            Entry {
                id: "hidden",
                label: "Hidden",
                pinned: false,
                active: true,
            },
            Entry {
                id: "visible",
                label: "Visible",
                pinned: true,
                active: false,
            },
        ];
        assert!(matches!(rows(Region::Sidebar, &entries, true).as_slice(), [
            Row::Entry { entry, can_pin: true }, Row::Browse { separator_before: true }, Row::Create { separator_before: false }
        ] if entry.id == "hidden" && entry.active));
        assert!(matches!(
            rows(Region::Conversation, &entries, false).as_slice(),
            [
                Row::Entry { can_pin: false, .. },
                Row::Entry { can_pin: false, .. },
                Row::Create {
                    separator_before: true
                }
            ]
        ));
        assert!(matches!(
            rows(Region::Rightbar, &entries, false).as_slice(),
            [Row::Create {
                separator_before: false
            }]
        ));
    }
}
