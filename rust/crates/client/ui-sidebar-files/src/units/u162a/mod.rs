//! Native GPUI Workspace Files Explorer & Search (`sidebarFiles`).
//!
//! Mirrors `packages/client/ui-sidebar-files/src/client`:
//! - `FilesTreeState`: per-pane directory tree expansion, cached directory listings,
//!   loading/error states, selected path, and navigator drawer toggle.
//! - `WorkspaceSearchPreferences` & `FilesSearchState`: workspace file/content search,
//!   `.gitignore` respect, hidden file toggle, and configurable exclusion rules.
//! - GPUI views: `render_files_body`, `render_navigator_toggle`.

pub mod locales;

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, ElementId, FontWeight, MouseButton, ScrollHandle, SharedString, Stateful, Window,
    div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "sidebarFiles";
pub const FILES_KIND: &str = "files";
pub const FILES_ID: &str = "dsh.sidebar-right.files";
pub const SEARCH_PREFERENCES_KEY: &str = "dsh.sidebar-files.search-preferences";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

pub fn t_fmt(locale: Locale, key: &str, vars: &[(&str, &str)]) -> String {
    let mut s = t(locale, key).to_string();
    for (k, v) in vars {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeEntryKind {
    Directory,
    File,
    Symlink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    pub name: String,
    pub path: String,
    pub kind: TreeEntryKind,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExclusionRule {
    pub pattern: String,
    pub enabled: bool,
    pub builtin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSearchPreferences {
    pub respect_gitignore: bool,
    pub include_hidden: bool,
    pub exclusions: Vec<ExclusionRule>,
}

impl Default for WorkspaceSearchPreferences {
    fn default() -> Self {
        Self {
            respect_gitignore: true,
            include_hidden: false,
            exclusions: vec![
                ExclusionRule {
                    pattern: "node_modules".into(),
                    enabled: true,
                    builtin: true,
                },
                ExclusionRule {
                    pattern: ".git".into(),
                    enabled: true,
                    builtin: true,
                },
                ExclusionRule {
                    pattern: "target".into(),
                    enabled: true,
                    builtin: true,
                },
            ],
        }
    }
}

impl WorkspaceSearchPreferences {
    pub fn is_excluded(&self, relative_path: &str) -> bool {
        if !self.include_hidden
            && relative_path
                .split('/')
                .any(|seg| seg.starts_with('.') && seg.len() > 1)
        {
            return true;
        }
        self.exclusions.iter().any(|rule| {
            rule.enabled
                && relative_path
                    .split('/')
                    .any(|seg| seg.eq_ignore_ascii_case(&rule.pattern))
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub path: String,
    pub line: Option<u32>,
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilesSearchState {
    pub query: String,
    pub loading: bool,
    pub error: Option<String>,
    pub matches: Vec<SearchMatch>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilesTreeState {
    pub root_path: String,
    pub expanded_dirs: BTreeSet<String>,
    pub entries_by_dir: BTreeMap<String, Vec<TreeEntry>>,
    pub loading_dirs: BTreeSet<String>,
    pub errors_by_dir: BTreeMap<String, String>,
    pub selected_path: Option<String>,
    pub navigator_open: bool,
    pub search_settings_open: bool,
    pub search: FilesSearchState,
    pub preferences: WorkspaceSearchPreferences,
}

impl FilesTreeState {
    pub fn new(root_path: impl Into<String>) -> Self {
        let root = root_path.into();
        let mut expanded_dirs = BTreeSet::new();
        expanded_dirs.insert(root.clone());
        Self {
            root_path: root,
            expanded_dirs,
            entries_by_dir: BTreeMap::new(),
            loading_dirs: BTreeSet::new(),
            errors_by_dir: BTreeMap::new(),
            selected_path: None,
            navigator_open: false,
            search_settings_open: false,
            search: FilesSearchState::default(),
            preferences: WorkspaceSearchPreferences::default(),
        }
    }

    pub fn toggle_dir(&mut self, path: &str) -> bool {
        if !self.expanded_dirs.remove(path) {
            self.expanded_dirs.insert(path.to_string());
            true
        } else {
            false
        }
    }

    /// Sort directory entries: directories first, then case-insensitive alphabetical.
    pub fn set_dir_entries(&mut self, dir: impl Into<String>, mut entries: Vec<TreeEntry>) {
        entries.sort_by(|a, b| {
            let a_dir = a.kind == TreeEntryKind::Directory;
            let b_dir = b.kind == TreeEntryKind::Directory;
            b_dir
                .cmp(&a_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        let dir = dir.into();
        self.loading_dirs.remove(&dir);
        self.errors_by_dir.remove(&dir);
        self.entries_by_dir.insert(dir, entries);
    }

    /// Flatten visible tree rows `(depth, &TreeEntry)` for rendering.
    pub fn visible_rows(&self) -> Vec<(usize, &TreeEntry)> {
        let mut out = Vec::new();
        self.collect_rows(&self.root_path, 0, &mut out);
        out
    }

    fn collect_rows<'a>(&'a self, dir: &str, depth: usize, out: &mut Vec<(usize, &'a TreeEntry)>) {
        let Some(entries) = self.entries_by_dir.get(dir) else {
            return;
        };
        for entry in entries {
            out.push((depth, entry));
            if entry.kind == TreeEntryKind::Directory && self.expanded_dirs.contains(&entry.path) {
                self.collect_rows(&entry.path, depth + 1, out);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilesAction {
    ToggleDir(String),
    SelectFile(String),
    OpenFile(String),
    Reload,
    ClearSearch,
    ToggleSearchSettings,
    ToggleGitignore,
    ToggleHidden,
    ToggleExclusion(String),
    ToggleNavigator,
}

pub type Dispatch = Rc<dyn Fn(FilesAction, &mut Window, &mut App)>;

/// Toggle button rendered beside document previews to show/hide the workspace navigator.
pub fn render_navigator_toggle(
    open: bool,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let d = Rc::clone(dispatch);
    let _label = t(locale, "navigator.toggle");
    div()
        .id("files-navigator-toggle")
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(radius::SM))
        .when(open, |s| s.bg(p.alias_interactive_bg_hover))
        .cursor_pointer()
        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
            d(FilesAction::ToggleNavigator, w, cx);
        })
        .child(icon("folder-open-outline").size(15.0).color(if open {
            p.alias_label_primary
        } else {
            p.alias_label_secondary
        }))
}

/// Render the full Files panel body (header, search bar, settings popover, tree or search matches).
pub fn render_files_body(
    state: &FilesTreeState,
    _scroll: &ScrollHandle,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let d_reload = Rc::clone(dispatch);
    let d_settings = Rc::clone(dispatch);

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .h(px(36.0))
        .px(px(12.0))
        .border_b_1()
        .border_color(p.alias_border_l1)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .child(
                    icon("folder-open-outline")
                        .size(14.0)
                        .color(p.alias_label_secondary),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .truncate()
                        .child(SharedString::from(state.root_path.clone())),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(
                    div()
                        .id("files-search-settings-btn")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(radius::XS))
                        .when(state.search_settings_open, |s| {
                            s.bg(p.alias_interactive_bg_hover)
                        })
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            d_settings(FilesAction::ToggleSearchSettings, w, cx);
                        })
                        .child(
                            icon("settings-outline")
                                .size(14.0)
                                .color(p.alias_label_secondary),
                        ),
                )
                .child(
                    div()
                        .id("files-reload-btn")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(radius::XS))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            d_reload(FilesAction::Reload, w, cx);
                        })
                        .child(
                            icon("refresh-outline")
                                .size(14.0)
                                .color(p.alias_label_secondary),
                        ),
                ),
        );

    let mut body = div().flex().flex_col().size_full().child(header);

    // Optional search preferences panel
    if state.search_settings_open {
        let d_git = Rc::clone(dispatch);
        let d_hid = Rc::clone(dispatch);
        let mut settings_box = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(10.0))
            .border_b_1()
            .border_color(p.alias_border_l1)
            .bg(p.alias_bg_layer_1)
            .child(
                div()
                    .id("files-pref-gitignore")
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(26.0))
                    .px(px(6.0))
                    .rounded(px(radius::XS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_git(FilesAction::ToggleGitignore, w, cx);
                    })
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_primary)
                            .child(".gitignore"),
                    )
                    .when(state.preferences.respect_gitignore, |s| {
                        s.child(
                            icon("check-outline")
                                .size(13.0)
                                .color(p.alias_brand_primary),
                        )
                    }),
            )
            .child(
                div()
                    .id("files-pref-hidden")
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(26.0))
                    .px(px(6.0))
                    .rounded(px(radius::XS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_hid(FilesAction::ToggleHidden, w, cx);
                    })
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_primary)
                            .child("Hidden files"),
                    )
                    .when(state.preferences.include_hidden, |s| {
                        s.child(
                            icon("check-outline")
                                .size(13.0)
                                .color(p.alias_brand_primary),
                        )
                    }),
            );
        for rule in &state.preferences.exclusions {
            let pat = rule.pattern.clone();
            let d_ex = Rc::clone(dispatch);
            settings_box = settings_box.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "files-pref-excl-{}",
                        rule.pattern
                    ))))
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(24.0))
                    .px(px(6.0))
                    .rounded(px(radius::XS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_ex(FilesAction::ToggleExclusion(pat.clone()), w, cx);
                    })
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_secondary)
                            .child(SharedString::from(rule.pattern.clone())),
                    )
                    .when(rule.enabled, |s| {
                        s.child(
                            icon("check-outline")
                                .size(12.0)
                                .color(p.alias_brand_primary),
                        )
                    }),
            );
        }
        body = body.child(settings_box);
    }

    // Search results mode or directory tree mode
    let mut content = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(6.0))
        .gap(px(1.0));

    if !state.search.query.trim().is_empty() {
        if state.search.matches.is_empty() {
            content = content.child(
                div()
                    .p(px(16.0))
                    .text_size(px(13.0))
                    .text_color(p.alias_label_tertiary)
                    .child(t(locale, "search.empty")),
            );
        } else {
            for (idx, m) in state.search.matches.iter().enumerate() {
                let path = m.path.clone();
                let d_open = Rc::clone(dispatch);
                content = content.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "files-match-{idx}"
                        ))))
                        .flex()
                        .flex_col()
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(radius::SM))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            d_open(FilesAction::OpenFile(path.clone()), w, cx);
                        })
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.alias_label_primary)
                                .truncate()
                                .child(SharedString::from(m.path.clone())),
                        )
                        .when_some(m.snippet.clone(), |el, snip| {
                            el.child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(p.alias_label_tertiary)
                                    .truncate()
                                    .child(SharedString::from(snip)),
                            )
                        }),
                );
            }
        }
    } else {
        let rows = state.visible_rows();
        if rows.is_empty() {
            content = content.child(
                div()
                    .p(px(16.0))
                    .text_size(px(13.0))
                    .text_color(p.alias_label_tertiary)
                    .child(t(locale, "empty")),
            );
        } else {
            for (depth, entry) in rows {
                let is_dir = entry.kind == TreeEntryKind::Directory;
                let expanded = is_dir && state.expanded_dirs.contains(&entry.path);
                let selected = state.selected_path.as_deref() == Some(entry.path.as_str());
                let path = entry.path.clone();
                let d_click = Rc::clone(dispatch);
                let indent = 8.0 + (depth as f32) * 14.0;

                let mut row = div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "files-node-{}",
                        entry.path
                    ))))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(28.0))
                    .pl(px(indent))
                    .pr(px(8.0))
                    .rounded(px(radius::SM))
                    .when(selected, |s| s.bg(p.alias_interactive_bg_hover))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        if is_dir {
                            d_click(FilesAction::ToggleDir(path.clone()), w, cx);
                        } else {
                            d_click(FilesAction::OpenFile(path.clone()), w, cx);
                        }
                    });

                if is_dir {
                    row = row
                        .child(
                            icon(if expanded {
                                "chevron-down-outline"
                            } else {
                                "chevron-right-outline"
                            })
                            .size(11.0)
                            .color(p.alias_label_tertiary),
                        )
                        .child(
                            icon(if expanded {
                                "folder-open"
                            } else {
                                "folder-close"
                            })
                            .size(14.0)
                            .color(p.alias_label_secondary),
                        );
                } else {
                    row = row.child(icon("deliver-doc").size(14.0).color(p.alias_label_tertiary));
                }

                row = row.child(
                    div()
                        .text_size(px(13.0))
                        .text_color(if selected {
                            p.alias_label_primary
                        } else {
                            p.alias_label_secondary
                        })
                        .truncate()
                        .child(SharedString::from(entry.name.clone())),
                );
                content = content.child(row);
            }
        }
    }

    body.child(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_keys() {
        let langs = [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ];
        for lang in langs {
            for key in locales::KEYS {
                assert!(
                    locales::lookup(lang, key).is_some(),
                    "missing {key} in {lang:?}"
                );
            }
        }
    }

    #[test]
    fn tree_sorts_directories_before_files_and_expands_children() {
        let mut tree = FilesTreeState::new("/repo");
        tree.set_dir_entries(
            "/repo",
            vec![
                TreeEntry {
                    name: "README.md".into(),
                    path: "/repo/README.md".into(),
                    kind: TreeEntryKind::File,
                    size_bytes: Some(120),
                },
                TreeEntry {
                    name: "src".into(),
                    path: "/repo/src".into(),
                    kind: TreeEntryKind::Directory,
                    size_bytes: None,
                },
            ],
        );
        tree.set_dir_entries(
            "/repo/src",
            vec![TreeEntry {
                name: "main.rs".into(),
                path: "/repo/src/main.rs".into(),
                kind: TreeEntryKind::File,
                size_bytes: Some(42),
            }],
        );
        let collapsed: Vec<&str> = tree
            .visible_rows()
            .into_iter()
            .map(|(_, e)| e.name.as_str())
            .collect();
        assert_eq!(collapsed, vec!["src", "README.md"]);

        tree.toggle_dir("/repo/src");
        let expanded: Vec<(usize, &str)> = tree
            .visible_rows()
            .into_iter()
            .map(|(d, e)| (d, e.name.as_str()))
            .collect();
        assert_eq!(expanded, vec![(0, "src"), (1, "main.rs"), (0, "README.md")]);
    }

    #[test]
    fn search_preferences_exclude_hidden_and_configured_dirs() {
        let mut prefs = WorkspaceSearchPreferences::default();
        assert!(prefs.is_excluded("node_modules/foo/index.js"));
        assert!(prefs.is_excluded(".env"));
        assert!(!prefs.is_excluded("src/main.rs"));

        prefs.include_hidden = true;
        assert!(!prefs.is_excluded(".env"));
    }
}
