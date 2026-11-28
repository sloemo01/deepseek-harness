//! Remote directory picker's two-column view state.

use std::rc::Rc;

mod copy;
mod view;
pub use view::{DirectoryDialog, Selection};

pub const SLOW_SCAN_MS: u64 = 300;
pub const PARENT_WAIT_MS: u64 = 200;
pub const DRAFT_PREVIEW_MS: u64 = 250;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub path: String,
    pub home: String,
    pub crumbs: Vec<Entry>,
    pub entries: Vec<Entry>,
    pub truncated: bool,
}

impl Listing {
    fn windows(&self) -> bool {
        self.home.contains('\\')
    }

    pub fn display_crumbs(&self, home_label: &str) -> Vec<Entry> {
        let Some(index) = self.crumbs.iter().position(|crumb| crumb.path == self.home) else {
            return self.crumbs.clone();
        };
        let mut crumbs = vec![Entry {
            name: home_label.into(),
            path: self.home.clone(),
            hidden: false,
        }];
        crumbs.extend(self.crumbs[index + 1..].iter().cloned());
        crumbs
    }

    pub fn draft_directory<'a>(&self, draft: &'a str) -> Option<&'a str> {
        let index = draft.rfind(|ch| ch == '/' || self.windows() && ch == '\\')?;
        Some(&draft[..=index])
    }

    pub fn draft_prefix<'a>(
        &self,
        draft: &'a str,
        last_scan: Option<(&str, &str)>,
    ) -> Option<&'a str> {
        let directory = self.draft_directory(draft)?;
        let sep = if self.windows() { '\\' } else { '/' };
        let same = if self.path.ends_with(sep) {
            directory == self.path
        } else {
            directory.strip_suffix(sep) == Some(&self.path)
        };
        if same || last_scan == Some((directory, self.path.as_str())) {
            Some(&draft[directory.len()..])
        } else {
            None
        }
    }
}

pub fn visible_entries<'a>(
    entries: &'a [Entry],
    selected_path: Option<&str>,
    show_hidden: bool,
    prefix: Option<&str>,
) -> Vec<&'a Entry> {
    let prefix = prefix.unwrap_or_default().to_lowercase();
    let matches = |entry: &Entry| {
        (show_hidden || !entry.hidden || prefix.starts_with('.'))
            && entry.name.to_lowercase().starts_with(&prefix)
    };
    let narrowing = !prefix.is_empty() && entries.iter().any(matches);
    entries
        .iter()
        .filter(|entry| {
            selected_path == Some(entry.path.as_str())
                || if narrowing {
                    matches(entry)
                } else {
                    show_hidden || !entry.hidden
                }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket(u64);

pub struct Request {
    pub ticket: Ticket,
    pub path: Option<String>,
}

pub enum Step {
    Ignored,
    Landed,
    LoadParent {
        request: Request,
        permit_early_landing: bool,
    },
}

enum Scan {
    Navigate {
        draft_follow: bool,
        requested: Option<String>,
    },
    Select,
    Parent {
        target: Rc<Listing>,
        early: bool,
        landed: bool,
    },
}

#[derive(Default)]
pub struct Browser {
    open: bool,
    epoch: u64,
    scan: Option<(Ticket, Scan)>,
    pub left: Option<Rc<Listing>>,
    pub selected: Option<Entry>,
    pub right: Option<Rc<Listing>>,
    pub show_hidden: bool,
    pub error: Option<String>,
    last_preview: Option<(String, String)>,
}

impl Browser {
    pub fn show(&mut self) -> Option<Request> {
        if self.open {
            return None;
        }
        self.open = true;
        self.left = None;
        self.selected = None;
        self.right = None;
        self.show_hidden = false;
        self.navigate(None, false)
    }

    pub fn close(&mut self) {
        self.open = false;
        self.scan = None;
        self.error = None;
        self.last_preview = None;
    }

    pub fn target(&self) -> Option<&str> {
        if !self.open {
            return None;
        }
        self.selected
            .as_ref()
            .map(|entry| entry.path.as_str())
            .or_else(|| self.left.as_ref().map(|listing| listing.path.as_str()))
    }

    pub fn loading(&self) -> bool {
        self.scan
            .as_ref()
            .is_some_and(|(_, scan)| !matches!(scan, Scan::Parent { landed: true, .. }))
    }

    pub fn prefix<'a>(&self, listing: &Listing, draft: &'a str) -> Option<&'a str> {
        listing.draft_prefix(
            draft,
            self.last_preview
                .as_ref()
                .map(|(requested, landed)| (requested.as_str(), landed.as_str())),
        )
    }

    pub fn navigate(&mut self, path: Option<String>, draft_follow: bool) -> Option<Request> {
        if !self.open {
            return None;
        }
        if !draft_follow {
            self.error = None;
        }
        Some(self.start(
            path.clone(),
            Scan::Navigate {
                draft_follow,
                requested: path,
            },
        ))
    }

    pub fn select(&mut self, entry: Entry) -> Option<Request> {
        if !self.open {
            return None;
        }
        let path = entry.path.clone();
        self.selected = Some(entry);
        self.right = None;
        self.error = None;
        Some(self.start(Some(path), Scan::Select))
    }

    fn start(&mut self, path: Option<String>, scan: Scan) -> Request {
        self.epoch += 1;
        let ticket = Ticket(self.epoch);
        self.scan = Some((ticket, scan));
        Request { ticket, path }
    }

    pub fn settle(&mut self, ticket: Ticket, response: Result<Listing, String>) -> Step {
        if self.scan.as_ref().map(|(active, _)| *active) != Some(ticket) {
            return Step::Ignored;
        }
        let (_, scan) = self.scan.take().unwrap();
        match (scan, response) {
            (
                Scan::Navigate {
                    draft_follow,
                    requested,
                },
                Ok(target),
            ) => {
                if draft_follow {
                    if let Some(requested) = requested {
                        self.last_preview = Some((requested, target.path.clone()));
                    }
                    self.error = None;
                }
                let target = Rc::new(target);
                let depth = target.display_crumbs("").len();
                if depth > 1
                    && let Some(crumb) = target.crumbs.get(target.crumbs.len().saturating_sub(2))
                {
                    let request = self.start(
                        Some(crumb.path.clone()),
                        Scan::Parent {
                            target,
                            early: !draft_follow,
                            landed: false,
                        },
                    );
                    return Step::LoadParent {
                        request,
                        permit_early_landing: !draft_follow,
                    };
                }
                self.land_single(target);
            }
            (Scan::Navigate { draft_follow, .. }, Err(failure)) => {
                if !draft_follow {
                    self.error = Some(failure);
                }
            }
            (Scan::Select, Ok(listing)) => self.right = Some(Rc::new(listing)),
            (Scan::Select, Err(failure)) => {
                self.selected = None;
                self.error = Some(failure);
            }
            (Scan::Parent { target, landed, .. }, result) => {
                if let Ok(parent) = result {
                    let selected = parent
                        .entries
                        .iter()
                        .find(|entry| {
                            if parent.windows() {
                                entry.path.to_lowercase() == target.path.to_lowercase()
                            } else {
                                entry.path == target.path
                            }
                        })
                        .cloned();
                    if selected.is_some() {
                        self.left = Some(Rc::new(parent));
                        self.selected = selected;
                        self.right = Some(target);
                        return Step::Landed;
                    }
                }
                if !landed {
                    self.land_single(target);
                }
            }
        }
        Step::Landed
    }

    pub fn parent_wait_expired(&mut self, ticket: Ticket) -> bool {
        let Some((
            active,
            Scan::Parent {
                target,
                early: true,
                landed,
            },
        )) = self.scan.as_mut()
        else {
            return false;
        };
        if *active != ticket || *landed {
            return false;
        }
        *landed = true;
        let target = target.clone();
        self.land_single(target);
        true
    }

    fn land_single(&mut self, target: Rc<Listing>) {
        self.left = Some(target);
        self.selected = None;
        self.right = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, path: &str) -> Entry {
        Entry {
            name: name.into(),
            path: path.into(),
            hidden: name.starts_with('.'),
        }
    }

    fn listing(path: &str, crumbs: Vec<Entry>, entries: Vec<Entry>) -> Listing {
        Listing {
            path: path.into(),
            home: "/home".into(),
            crumbs,
            entries,
            truncated: false,
        }
    }

    #[test]
    fn bounded_navigation_can_land_before_parent_and_then_upgrade() {
        let mut browser = Browser::default();
        let home = entry("home", "/home");
        let path = entry("work", "/home/work");
        let initial = browser.show().unwrap();
        let navigation = browser.navigate(Some(path.path.clone()), false).unwrap();
        assert!(matches!(
            browser.settle(initial.ticket, Err("stale".into())),
            Step::Ignored
        ));
        let Step::LoadParent {
            request,
            permit_early_landing: true,
        } = browser.settle(
            navigation.ticket,
            Ok(listing(
                &path.path,
                vec![home.clone(), path.clone()],
                vec![],
            )),
        )
        else {
            panic!("load parent");
        };
        assert!(browser.parent_wait_expired(request.ticket));
        assert!(!browser.loading());
        assert_eq!(browser.target(), Some("/home/work"));
        assert!(matches!(
            browser.settle(
                request.ticket,
                Ok(listing("/home", vec![home], vec![path.clone()]))
            ),
            Step::Landed
        ));
        assert_eq!(browser.selected, Some(path));
        assert!(browser.right.is_some());
    }

    #[test]
    fn prefix_filter_keeps_its_selection_and_only_reveals_matching_hidden_rows() {
        let entries = [
            entry(".cache", "/.cache"),
            entry(".configs", "/.configs"),
            entry("Docs", "/Docs"),
        ];
        assert_eq!(
            visible_entries(&entries, Some("/Docs"), false, Some(".ca")),
            [&entries[0], &entries[2]]
        );
        assert_eq!(
            visible_entries(&entries, Some("/.cache"), false, Some(".miss")),
            [&entries[0], &entries[2]]
        );
    }
}
