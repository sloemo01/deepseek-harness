//! Native GPUI File Context-Menu Actions (`fileActions`).
//!
//! Mirrors `packages/client/ui-file-actions/src/client`:
//! - Structured file actions (Open, Reveal in OS File Manager, Copy Path, Copy Relative Path,
//!   Download, Rename, Delete) with capability gating and localized labels.
//! - GPUI menu renderer: `render_file_actions_menu`.

pub mod locales;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, ElementId, MouseButton, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "fileActions";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileActionTarget {
    pub absolute_path: String,
    pub relative_path: Option<String>,
    pub is_directory: bool,
    pub can_reveal: bool,
    pub can_download: bool,
    pub can_delete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileActionKind {
    Open,
    RevealInFileManager,
    CopyAbsolutePath,
    CopyRelativePath,
    Download,
    Rename,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileActionItem {
    pub kind: FileActionKind,
    pub label: String,
    pub icon_glyph: &'static str,
    pub danger: bool,
}

pub fn build_file_actions(target: &FileActionTarget, locale: Locale) -> Vec<FileActionItem> {
    let mut items = Vec::new();
    if !target.is_directory {
        items.push(FileActionItem {
            kind: FileActionKind::Open,
            label: t(locale, "open").to_string(),
            icon_glyph: "deliver-doc",
            danger: false,
        });
    }
    if target.can_reveal {
        items.push(FileActionItem {
            kind: FileActionKind::RevealInFileManager,
            label: t(locale, "reveal").to_string(),
            icon_glyph: "folder-open-outline",
            danger: false,
        });
    }
    items.push(FileActionItem {
        kind: FileActionKind::CopyAbsolutePath,
        label: t(locale, "copyPath").to_string(),
        icon_glyph: "copy-outline",
        danger: false,
    });
    if target.relative_path.is_some() {
        items.push(FileActionItem {
            kind: FileActionKind::CopyRelativePath,
            label: t(locale, "copyRelativePath").to_string(),
            icon_glyph: "copy-outline",
            danger: false,
        });
    }
    if target.can_download && !target.is_directory {
        items.push(FileActionItem {
            kind: FileActionKind::Download,
            label: t(locale, "download").to_string(),
            icon_glyph: "save-outline",
            danger: false,
        });
    }
    if target.can_delete {
        items.push(FileActionItem {
            kind: FileActionKind::Delete,
            label: t(locale, "delete").to_string(),
            icon_glyph: "trash-outline",
            danger: true,
        });
    }
    items
}

pub type Dispatch = Rc<dyn Fn(FileActionKind, &mut Window, &mut App)>;

pub fn render_file_actions_menu(
    target: &FileActionTarget,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let items = build_file_actions(target, locale);

    let mut menu = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .p(px(4.0))
        .min_w(px(180.0))
        .rounded(px(radius::MD))
        .bg(p.alias_bg_layer_2)
        .border_1()
        .border_color(p.alias_border_l2);

    for (idx, item) in items.into_iter().enumerate() {
        let kind = item.kind.clone();
        let d = Rc::clone(dispatch);
        let danger = item.danger;
        menu = menu.child(
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "file-action-{idx}"
                ))))
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(30.0))
                .px(px(8.0))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .hover(move |s| {
                    s.bg(if danger {
                        p.alias_interactive_bg_hover_danger
                    } else {
                        p.alias_interactive_bg_hover
                    })
                })
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d(kind.clone(), w, cx);
                })
                .child(
                    icon(item.icon_glyph)
                        .size(14.0)
                        .color(p.alias_label_secondary),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(p.alias_label_primary)
                        .child(SharedString::from(item.label)),
                ),
        );
    }

    menu
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_keys() {
        for lang in [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ] {
            for key in locales::KEYS {
                assert!(locales::lookup(lang, key).is_some(), "missing {key}");
            }
        }
    }

    #[test]
    fn builds_capability_gated_actions_for_file_vs_dir() {
        let file = FileActionTarget {
            absolute_path: "/repo/a.txt".into(),
            relative_path: Some("a.txt".into()),
            is_directory: false,
            can_reveal: true,
            can_download: true,
            can_delete: false,
        };
        let actions = build_file_actions(&file, Locale::En);
        assert!(actions.iter().any(|a| a.kind == FileActionKind::Open));
        assert!(actions.iter().any(|a| a.kind == FileActionKind::Download));
        assert!(!actions.iter().any(|a| a.kind == FileActionKind::Delete));
    }
}
