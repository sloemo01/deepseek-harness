//! Document icon sprite ported from `icon-sprite.ts`: the native counterpart
//! of the hidden `<svg>` whose `<symbol>` children carry every product icon.
//! A theme replaces artwork per symbol id; anything not replaced falls back
//! to the ui-primitives default, and the use site sizes and colors the icon.

use std::collections::BTreeMap;

/// Icon replacements keyed by sprite symbol id; see `ThemeDefinition.icons`.
pub type IconReplacements = BTreeMap<String, String>;

/// Root attributes that size or label one rendering, not the reusable
/// artwork: they drop when a document becomes a sprite symbol.
pub const DROPPED_ATTRIBUTES: &[&str] = &["width", "height", "xmlns", "class", "aria-hidden"];

/// Validate one replacement SVG document against the sprite constraints of
/// `validateIcons` in the oracle's `client/index.ts`. Untyped dynamic-package
/// callers reach this boundary, so every failure is a teaching error naming
/// the theme, the symbol and the exact problem.
///
/// `is_known_symbol` answers whether the id exists in ui-primitives'
/// `ICON_SYMBOLS` (`dsw-icon-<glyph>-<weight>`); the caller supplies the
/// inventory so this module stays platform-neutral.
pub fn validate_icon_markup(
    theme: &str,
    name: &str,
    markup: &str,
    is_known_symbol: impl Fn(&str) -> bool,
) -> Result<(), String> {
    let fail = |problem: &str| format!("theme \"{theme}\" icon \"{name}\" {problem}");
    if !is_known_symbol(name) {
        return Err(fail("is not an ICON_SYMBOLS id"));
    }
    if !is_svg_document(markup) {
        return Err(fail("is not a well-formed SVG-namespace <svg> document"));
    }
    if !has_viewbox(markup) {
        return Err(fail("needs a viewBox"));
    }
    if contains_element(markup, "style") || contains_element(markup, "script") {
        return Err(fail("must not contain <style> or <script>"));
    }
    for id in element_ids(markup) {
        if !id.starts_with(&format!("{name}-")) {
            return Err(fail(&format!(
                "element id \"{id}\" must start with \"{name}-\""
            )));
        }
    }
    Ok(())
}

/// Validate a whole replacement map; returns the validated copy.
pub fn validate_icons(
    theme: &str,
    icons: &IconReplacements,
    is_known_symbol: impl Fn(&str) -> bool,
) -> Result<IconReplacements, String> {
    for (name, markup) in icons {
        validate_icon_markup(theme, name, markup, &is_known_symbol)?;
    }
    Ok(icons.clone())
}

/// The icon sprite: one resolved markup per symbol id, replacement or
/// fallback, updated only when a theme change actually moves a symbol (the
/// oracle compares markup strings before re-rendering).
#[derive(Clone, Debug, Default)]
pub struct IconSprite {
    /// `symbol id → svg document` currently rendered.
    rendered: BTreeMap<String, String>,
}

impl IconSprite {
    pub fn new() -> Self {
        Self::default()
    }

    /// Currently rendered markup for a symbol id.
    pub fn rendered(&self, id: &str) -> Option<&str> {
        self.rendered.get(id).map(String::as_str)
    }

    /// Reconcile the sprite against the active theme's replacements.
    /// `fallbacks` is the ui-primitives `ICON_SYMBOLS` inventory
    /// (`symbol id → default markup`); replacements win per id. Returns the
    /// ids whose rendered markup changed — the native presenter re-renders
    /// exactly those symbols.
    pub fn apply(
        &mut self,
        fallbacks: &BTreeMap<String, String>,
        replacements: Option<&IconReplacements>,
    ) -> Vec<String> {
        let mut changed = Vec::new();
        for (id, fallback) in fallbacks {
            let markup = replacements
                .and_then(|set| set.get(id))
                .map(String::as_str)
                .unwrap_or(fallback.as_str());
            if self.rendered.get(id).map(String::as_str) == Some(markup) {
                continue;
            }
            self.rendered.insert(id.clone(), markup.to_owned());
            changed.push(id.clone());
        }
        changed
    }
}

fn is_svg_document(markup: &str) -> bool {
    let trimmed = markup.trim_start();
    // The document element must be an SVG-namespace <svg> root. A parse error
    // surface (`<parsererror>` in the browser) has no native counterpart —
    // malformed XML simply fails the root check here.
    (trimmed.starts_with("<svg") || trimmed.starts_with("<svg "))
        && !trimmed.starts_with("<parsererror")
}

fn has_viewbox(markup: &str) -> bool {
    root_tag(markup).is_some_and(|tag| tag.contains("viewBox"))
}

fn root_tag(markup: &str) -> Option<&str> {
    let start = markup.trim_start();
    if !start.starts_with("<svg") {
        return None;
    }
    let end = start.find('>')?;
    Some(&start[..end])
}

fn contains_element(markup: &str, local: &str) -> bool {
    markup.contains(&format!("<{local}")) || markup.contains(&format!("<{local} "))
}

/// Collect the `id="…"` attributes of descendant elements (the sprite namespace check).
fn element_ids(markup: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for part in markup.split("id=\"").skip(1) {
        if let Some(id) = part.split('\"').next() {
            ids.push(id.to_owned());
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(id: &str) -> bool {
        id.starts_with("dsw-icon-")
    }

    const VALID: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\"><path id=\"dsw-icon-plus-outline-medium-stem\" d=\"M8 3v10\"/></svg>";

    #[test]
    fn valid_document_passes() {
        assert!(
            validate_icon_markup("ocean", "dsw-icon-plus-outline-medium", VALID, known).is_ok()
        );
    }

    #[test]
    fn unknown_symbol_ids_fail() {
        let error = validate_icon_markup("ocean", "not-an-icon", VALID, known).unwrap_err();
        assert_eq!(
            error,
            "theme \"ocean\" icon \"not-an-icon\" is not an ICON_SYMBOLS id"
        );
    }

    #[test]
    fn missing_viewbox_fails() {
        let error = validate_icon_markup(
            "ocean",
            "dsw-icon-plus-outline-medium",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
            known,
        )
        .unwrap_err();
        assert_eq!(
            error,
            "theme \"ocean\" icon \"dsw-icon-plus-outline-medium\" needs a viewBox"
        );
    }

    #[test]
    fn style_and_script_fail() {
        let markup = "<svg viewBox=\"0 0 1 1\"><style>.a{}</style></svg>";
        let error = validate_icon_markup("ocean", "dsw-icon-plus-outline-medium", markup, known)
            .unwrap_err();
        assert!(
            error.ends_with("must not contain <style> or <script>"),
            "{error}"
        );
    }

    #[test]
    fn foreign_element_ids_fail_with_exact_text() {
        let markup = "<svg viewBox=\"0 0 1 1\"><path id=\"stray\"/></svg>";
        let error = validate_icon_markup("ocean", "dsw-icon-plus-outline-medium", markup, known)
            .unwrap_err();
        assert_eq!(
            error,
            "theme \"ocean\" icon \"dsw-icon-plus-outline-medium\" element id \"stray\" must start with \"dsw-icon-plus-outline-medium-\""
        );
    }

    #[test]
    fn non_svg_roots_fail() {
        let error = validate_icon_markup("ocean", "dsw-icon-plus-outline-medium", "<div/>", known)
            .unwrap_err();
        assert!(error.ends_with("is not a well-formed SVG-namespace <svg> document"));
    }

    #[test]
    fn replacements_win_and_only_changes_report() {
        let mut sprite = IconSprite::new();
        let fallbacks = BTreeMap::from([(
            "dsw-icon-sun-outline-medium".to_owned(),
            "<svg viewBox=\"0 0 1 1\"/>".to_owned(),
        )]);
        let changed = sprite.apply(&fallbacks, None);
        assert_eq!(changed, vec!["dsw-icon-sun-outline-medium"]);
        // Same input: no symbols re-render.
        assert!(sprite.apply(&fallbacks, None).is_empty());
        let replacement = "<svg viewBox=\"0 0 1 1\"><circle/></svg>";
        let set = BTreeMap::from([(
            "dsw-icon-sun-outline-medium".to_owned(),
            replacement.to_owned(),
        )]);
        assert_eq!(
            sprite.apply(&fallbacks, Some(&set)),
            vec!["dsw-icon-sun-outline-medium"]
        );
        assert_eq!(
            sprite.rendered("dsw-icon-sun-outline-medium"),
            Some(replacement)
        );
        // Dropping the replacement restores the fallback.
        assert_eq!(
            sprite.apply(&fallbacks, None),
            vec!["dsw-icon-sun-outline-medium"]
        );
        assert_eq!(
            sprite.rendered("dsw-icon-sun-outline-medium"),
            Some("<svg viewBox=\"0 0 1 1\"/>")
        );
    }
}
