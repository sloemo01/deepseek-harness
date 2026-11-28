//! Localized copy adapters for Markdown primitives.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::Locale;

use crate::units::u115a::locale::{common_t, t};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownToolbarLabels {
    pub code_label: String,
    pub wrap_label: String,
    pub unwrap_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownCodeLabels {
    pub copy_label: String,
    pub copied_label: String,
    pub toolbar_labels: MarkdownToolbarLabels,
}

/// Complete Markdown chrome copy for one locale revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkdownLabels {
    pub code: MarkdownCodeLabels,
    pub footnotes: String,
}

/// Build labels using the same effective composition as the web translator:
/// common controls come from the shared catalog and feature footnote copy is
/// accepted through the Chat seat. The native shared catalog owns both today.
pub fn markdown_labels(locale: Locale) -> MarkdownLabels {
    let _feature_seat = |key: &str| t(locale, key);
    MarkdownLabels {
        code: MarkdownCodeLabels {
            copy_label: common_t(locale, "copy"),
            copied_label: common_t(locale, "copied"),
            toolbar_labels: MarkdownToolbarLabels {
                code_label: common_t(locale, "codeBlock.title"),
                wrap_label: common_t(locale, "codeBlock.wrap"),
                unwrap_label: common_t(locale, "codeBlock.unwrap"),
            },
        },
        footnotes: common_t(locale, "markdown.footnotes"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_labels_use_shared_copy_verbatim() {
        let en = markdown_labels(Locale::En);
        assert_eq!(en.code.copy_label, "Copy");
        assert_eq!(en.code.copied_label, "Copied");
        assert_eq!(en.code.toolbar_labels.code_label, "Code block");
        assert_eq!(en.code.toolbar_labels.wrap_label, "Wrap lines");
        assert_eq!(en.code.toolbar_labels.unwrap_label, "Do not wrap lines");
        assert_eq!(en.footnotes, "Footnotes");
    }
}
