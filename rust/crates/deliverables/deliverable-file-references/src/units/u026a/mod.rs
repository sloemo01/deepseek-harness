//! Shared desktop file-reference guidance (`ui:deliverable-file-references`) registered on
//! the system prompt without mounting a GUI.
//!
//! Ported from `packages/deliverables/deliverable-file-references/src/index.ts`.

pub const PLUGIN_NAME: &str = "deliverable-file-references";
pub const SECTION_NAME: &str = "ui:deliverable-file-references";
pub const SECTION_RETIREMENT: &str =
    "The instructions for ui:deliverable-file-references no longer apply.";

/// Exact static guidance for primary outputs, `present` deliverables, and absolute file links.
pub const FILE_REFERENCE_PROMPT: &str = concat!(
    "Prefer showing the primary results within your final response alongside a brief explanation. ",
    "Use ![Description](</absolute/path/to/image.png>) when an image supports an explanation or comparison. ",
    "Use [Description](</absolute/path/to/image.png>) when referring to an image or listing files. ",
    "Enclose Markdown file destinations in angle brackets, especially paths containing spaces. ",
    "Do not call present just to list edited source files, or run commands to check whether a diff view will appear. ",
    "Use present to publish complete deliverables, including images, Office documents, spreadsheets, and slide decks, ",
    "when separate access helps the user. Hosts that support file cards can show the presented file with preview and open actions. ",
    "Avoid repeating results already shown inline unless the separate card adds useful access. ",
    "Outside commands, configuration expressions, and code blocks, link every mention of an existing file, including repeats and tables, ",
    "to its absolute path; append #L24 or #L24-L30 to the target for known lines. ",
    "Use the filename or a clear alias as the label, adding only enough parent directories to distinguish files; ",
    "keep full paths out of labels. Default to the name alone; when precise locations matter, append :24 or :24–30, ",
    "with no # or L in the line suffix."
);

/// System prompt section descriptor for `deliverable-file-references`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliverableFileReferenceSection {
    pub name: &'static str,
    pub order: i32,
    pub text: &'static str,
    pub retirement: &'static str,
}

pub fn deliverable_file_reference_section(order: i32) -> DeliverableFileReferenceSection {
    DeliverableFileReferenceSection {
        name: SECTION_NAME,
        order,
        text: FILE_REFERENCE_PROMPT,
        retirement: SECTION_RETIREMENT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_exact_prompt_section_and_retirement() {
        let sec = deliverable_file_reference_section(50);
        assert_eq!(sec.name, "ui:deliverable-file-references");
        assert!(
            sec.text
                .contains("Use present to publish complete deliverables")
        );
        assert!(sec.text.contains("#L24-L30"));
        assert_eq!(sec.retirement, SECTION_RETIREMENT);
    }
}
