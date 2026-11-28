//! More-menu row projection and region-specific commands.

mod copy;
mod view;
pub use view::{EntryIcon, MenuAction, creator_prompt, menu_content};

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

pub trait MenuHost {
    fn dismiss(&mut self);
    fn open(&mut self, id: &str);
    fn pin(&mut self, id: &str);
    fn track(&mut self, region: &'static str, action: &'static str);
    fn browse(&mut self);
    fn append_draft(&mut self, preset: &'static str, prompt_key: &'static str);
}

#[derive(Clone, Copy)]
pub enum Action<'a> {
    Open(&'a str),
    Pin(&'a str),
    Browse,
    Create,
}

pub fn select(host: &mut impl MenuHost, region: Region, action: Action<'_>) {
    host.dismiss();
    match action {
        Action::Open(id) => host.open(id),
        Action::Pin(id) => host.pin(id),
        Action::Browse => {
            host.track(region.analytics(), "browse_plugins");
            host.browse();
        }
        Action::Create => {
            host.track(region.analytics(), "create_plugin");
            host.append_draft("cordis", region.prompt_key());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
