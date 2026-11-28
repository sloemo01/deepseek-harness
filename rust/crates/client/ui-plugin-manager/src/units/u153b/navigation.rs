//! Selection shared by the Plugins page and links from Settings and More.

/// Installed-tab content; contributed tabs retain their own identifiers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    List,
    More,
    Package {
        name: String,
        origin: Origin,
    },
    Item {
        id: String,
    },
    Row {
        name: String,
        row_id: String,
        origin: Origin,
    },
}

/// Breadcrumb context retained when opening bundle or row details.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    pub from_more: bool,
    pub return_tab: Option<String>,
}

/// Page selection owned by the Plugins registration, not by a mounted view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Navigation {
    pub view: View,
    pub tab: String,
}

impl Default for Navigation {
    fn default() -> Self {
        Self {
            view: View::List,
            tab: "installed".into(),
        }
    }
}

impl Navigation {
    /// Change the installed view without changing tab selection.
    pub fn set_view(&mut self, view: View) {
        self.view = view;
    }

    /// Change the tab without discarding the installed view.
    pub fn set_tab(&mut self, tab: String) {
        self.tab = tab;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_and_view_are_independent() {
        let mut nav = Navigation::default();
        assert_eq!(nav.tab, "installed");
        nav.set_tab("discover".into());
        nav.set_view(View::Package {
            name: "plugin".into(),
            origin: Origin {
                from_more: false,
                return_tab: Some("discover".into()),
            },
        });
        assert_eq!(nav.tab, "discover");
        nav.set_tab("installed".into());
        assert!(matches!(
            nav.view,
            View::Package {
                origin: Origin {
                    return_tab: Some(_),
                    ..
                },
                ..
            }
        ));
    }
}
