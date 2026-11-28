//! DOM snapshot hygiene primitives.
//!
//! The oracle implements these operations against browser `Element` objects.
//! The native migration keeps the exact string and tree semantics behind a
//! small platform-neutral element representation so GPUI, test harnesses, and
//! future browser-native front ends can share the same normalization logic.

/// One scoped class token: `_<local>_<hash>` where the local part may itself
/// contain underscores and the hash is lowercase ASCII alphanumeric.
pub fn fold_scoped_class_token(token: &str) -> &str {
    let Some(rest) = token.strip_prefix('_') else {
        return token;
    };
    let Some((local, hash)) = rest.rsplit_once('_') else {
        return token;
    };
    if local.is_empty()
        || hash.is_empty()
        || !hash
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    {
        return token;
    }
    local
}

/// Fold scoped tokens in one class attribute value; foreign tokens pass
/// through and whitespace runs collapse exactly like the oracle's split/join.
pub fn normalize_class_value(value: &str) -> String {
    value
        .split_whitespace()
        .map(fold_scoped_class_token)
        .collect::<Vec<_>>()
        .join(" ")
}

/// FNV-1a 32-bit over UTF-16 code units, matching JavaScript `charCodeAt`.
pub fn fingerprint(markup: &str) -> String {
    let mut hash = 0x811c9dc5_u32;
    for unit in markup.encode_utf16() {
        hash ^= u32::from(unit);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("{hash:08x}")
}

/// Platform-neutral element tree used for normalized snapshot publication.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementNode {
    pub tag: String,
    pub class: Option<String>,
    /// SVG payload fingerprint written as `data-content` after normalization.
    pub data_content: Option<String>,
    /// Raw SVG children markup before normalization.
    pub inner_html: String,
    pub children: Vec<ElementNode>,
}

impl ElementNode {
    pub fn new(tag: impl Into<String>) -> Self {
        Self {
            tag: tag.into(),
            class: None,
            data_content: None,
            inner_html: String::new(),
            children: Vec::new(),
        }
    }

    pub fn is_svg(&self) -> bool {
        self.tag.eq_ignore_ascii_case("svg")
    }

    fn has_scoped_class(&self) -> bool {
        self.class.as_deref().is_some_and(|value| {
            value
                .split_whitespace()
                .any(|token| fold_scoped_class_token(token) != token)
        })
    }

    /// Whether this subtree carries scoped classes or non-empty SVG internals.
    pub fn needs_normalization(&self) -> bool {
        self.has_scoped_class()
            || (self.is_svg() && (!self.inner_html.is_empty() || !self.children.is_empty()))
            || self.children.iter().any(Self::needs_normalization)
    }

    /// Return a normalized clone. The live tree is untouched.
    pub fn normalized_clone(&self) -> Self {
        let mut clone = self.clone();
        clone.normalize_in_place();
        clone
    }

    fn normalize_in_place(&mut self) {
        if let Some(class) = &self.class {
            self.class = Some(normalize_class_value(class));
        }
        if self.is_svg() && (!self.inner_html.is_empty() || !self.children.is_empty()) {
            let markup = if self.inner_html.is_empty() {
                self.children
                    .iter()
                    .map(|child| format!("<{}>", child.tag))
                    .collect::<String>()
            } else {
                self.inner_html.clone()
            };
            self.data_content = Some(fingerprint(&markup));
            self.inner_html.clear();
            self.children.clear();
        } else {
            for child in &mut self.children {
                child.normalize_in_place();
            }
        }
    }
}

/// Snapshot serializer facade. Native test runners register this object once;
/// `serialize` performs the same clone-then-normalize handoff as the vitest
/// serializer, leaving final rendering to the embedding snapshot printer.
pub struct DomSnapshotSerializer;

impl DomSnapshotSerializer {
    pub fn test(value: &ElementNode) -> bool {
        value.needs_normalization()
    }

    pub fn serialize(value: &ElementNode) -> ElementNode {
        value.normalized_clone()
    }
}

/// Registration is idempotent in process-local native harnesses. Unlike the
/// vitest hook this returns whether this call performed the registration.
pub fn register_dom_snapshot_serializer() -> bool {
    use std::sync::Once;
    static REGISTER: Once = Once::new();
    let mut first = false;
    REGISTER.call_once(|| {
        first = true;
    });
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_normalization_matches_css_module_shape() {
        assert_eq!(
            normalize_class_value("  _frame_334d2d plain _two_part_a1b2  "),
            "frame plain two_part"
        );
        assert_eq!(normalize_class_value("_bad_UPPER"), "_bad_UPPER");
    }

    #[test]
    fn fingerprint_uses_utf16_units() {
        assert_eq!(fingerprint(""), "811c9dc5");
        // U+1F600 is a surrogate pair in JavaScript; UTF-8 byte hashing would differ.
        assert_eq!(fingerprint("😀"), "cb31c4b8");
        assert_eq!(fingerprint("<path/>"), "9f5992a5");
    }
}

/// SVG descendants in document order.
pub fn svgs_of(root: &ElementNode) -> Vec<&ElementNode> {
    let mut result = Vec::new();
    fn walk<'a>(node: &'a ElementNode, output: &mut Vec<&'a ElementNode>) {
        if node.is_svg() {
            output.push(node);
        }
        for child in &node.children {
            walk(child, output);
        }
    }
    walk(root, &mut result);
    result
}

/// Whether a subtree needs serializer normalization.
pub fn needs_normalization(root: &ElementNode) -> bool {
    root.needs_normalization()
}
