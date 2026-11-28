//! Viewer brand copy, geometry and native mark adapter.
use super::viewer_context::ShareFacts;
use crate::units::u049a::liveshare_t;
use dsh_ui_prelude::{
    FishLogo, Locale,
    gpui::{
        AnyElement, App, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
        Styled, div, px,
    },
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerBrandModel {
    pub href: String,
    pub owner: String,
    pub inline_version: Option<String>,
    pub tooltip: String,
}
fn subject_tail(subject: &str) -> String {
    crate::units::u061a::identity_subject_label(subject)
}
pub fn strip_build_metadata(version: &str) -> String {
    version.split('+').next().unwrap_or(version).to_owned()
}
pub fn viewer_brand_model(facts: &ShareFacts, base_path: &str, locale: Locale) -> ViewerBrandModel {
    let unknown = liveshare_t(locale, "viewer.brand.ownerUnknown", &[]);
    let owner = facts
        .owner_display_name
        .clone()
        .or_else(|| facts.owner_subject_id.as_deref().map(subject_tail))
        .unwrap_or(unknown);
    let inline = facts.inline_version.as_deref().map(strip_build_metadata);
    let mut lines = vec![liveshare_t(
        locale,
        "viewer.brand.ownerLine",
        &[("owner", &owner)],
    )];
    if let Some(version) = &facts.version {
        lines.push(liveshare_t(
            locale,
            "viewer.brand.versionLine",
            &[("version", version)],
        ));
    }
    if let Some(relay) = &facts.relay {
        lines.push(liveshare_t(
            locale,
            "viewer.brand.relayLine",
            &[("relay", relay)],
        ));
    }
    ViewerBrandModel {
        href: format!("{}/", base_path.trim_end_matches('/')),
        owner,
        inline_version: inline,
        tooltip: lines.join("\n"),
    }
}
pub struct ViewerBrandName {
    pub model: ViewerBrandModel,
    pub open: Option<std::sync::Arc<dyn Fn(String) + Send + Sync>>,
}
impl ViewerBrandName {
    pub fn render(self, _cx: &mut App) -> AnyElement {
        let mut label = self.model.owner.clone();
        if let Some(version) = self.model.inline_version {
            label.push_str(&format!(" · {version}"));
        }
        let mut node = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .text_size(px(12.0))
            .whitespace_nowrap()
            .child(SharedString::from(label));
        if let Some(open) = self.open {
            let href = self.model.href.clone();
            node = node
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_event, _window, _cx| {
                    open(href.clone())
                });
        }
        node.into_any_element()
    }
}
pub fn viewer_brand_mark(size: f32) -> FishLogo {
    FishLogo::new(size)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_and_owner_fallbacks() {
        let facts = ShareFacts {
            owner_subject_id: Some("issuer:Alice".into()),
            inline_version: Some("1.2.3+abc".into()),
            ..Default::default()
        };
        let model = viewer_brand_model(&facts, "/dsh", Locale::En);
        assert_eq!(model.href, "/dsh/");
        assert_eq!(model.owner, "Alice");
        assert_eq!(model.inline_version.as_deref(), Some("1.2.3"));
    }
}
