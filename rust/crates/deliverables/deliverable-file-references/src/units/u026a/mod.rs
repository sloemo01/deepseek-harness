//! Migration unit `u026a`: desktop file-reference system-prompt guidance.
//!
//! Port of `packages/deliverables/deliverable-file-references/src/index.ts`: a
//! function plugin that registers one static system-prompt section teaching
//! clients how to reference primary outputs and existing files. The plugin
//! mounts no GUI and contributes no tools, contexts, or variables.
//!
//! Cross-lane facade: the TypeScript plugin injects the `systemPrompt` service
//! (`@deepseek-ai/dsh-system-prompt`), whose Rust port lives in
//! `dsh-core-system-prompt` unit `u042a` — still a placeholder at the time of
//! this migration. The narrow [`SystemPromptSections`] trait below is the exact
//! surface this unit needs (`section()` registration returning the exact Cordis
//! disposer); the integrator implements it over the real registry once `u042a`
//! lands, and [`DELIVERABLE_FILE_REFERENCES_ORDER`] must then resolve through
//! the registry's centrally allocated `SECTION_ORDERS.DELIVERABLE_FILE_REFERENCES`
//! instead of the mirrored constant.

/// Stable Loader identity (`export const name`).
pub const NAME: &str = "deliverable-file-references";

/// Required services (`export const inject`), in declaration order.
pub const INJECT: [&str; 1] = ["systemPrompt"];

/// Registered section name (`name` field of the section definition).
pub const SECTION_NAME: &str = "ui:deliverable-file-references";

/// Centrally allocated placement: `SECTION_ORDERS.DELIVERABLE_FILE_REFERENCES`
/// in `@deepseek-ai/dsh-system-prompt`. Mirrored verbatim; see module docs.
pub const DELIVERABLE_FILE_REFERENCES_ORDER: f64 = 9000.0;

/// Literal retirement notice admitted when no visible registration remains.
pub const RETIREMENT: &str = "The instructions for ui:deliverable-file-references no longer apply.";

/// Static Web guidance for primary outputs and existing-file references,
/// verbatim from the TypeScript `FILE_REFERENCE_PROMPT` concatenation. The
/// line-range suffix in the final sentence uses an EN DASH (U+2013), matching
/// the oracle exactly.
pub const FILE_REFERENCE_PROMPT: &str = concat!(
    "Prefer showing the primary results within your final response alongside a brief explanation. ",
    "Use ![Description](</absolute/path/to/image.png>) when an image supports an explanation or comparison. ",
    "Use [Description](</absolute/path/to/image.png>) when referring to an image or listing files. ",
    "Enclose Markdown file destinations in angle brackets, especially paths containing spaces. ",
    "Do not call present just to list edited source files, or run commands to check whether a diff view will appear. ",
    "Use present to publish complete deliverables, including images, Office documents, spreadsheets, and slide decks, when separate access helps the user. ",
    "Hosts that support file cards can show the presented file with preview and open actions. ",
    "Avoid repeating results already shown inline unless the separate card adds useful access. ",
    "Outside commands, configuration expressions, and code blocks, link every mention of an existing file, including repeats and tables, to its absolute path; append #L24 or #L24-L30 to the target for known lines. ",
    "Use the filename or a clear alias as the label, adding only enough parent directories to distinguish files; keep full paths out of labels. ",
    "Default to the name alone; when precise locations matter, append :24 or :24\u{2013}30, with no # or L in the line suffix.",
);

/// One contributed section of the system prompt (registry input), narrowed to
/// the fields this plugin sets. The full registry-owned definition in
/// `@deepseek-ai/dsh-system-prompt` also carries dynamic-text, `interpolate`,
/// `complete`, and `replacement` slots; this unit never uses them, and the
/// integrator may widen this struct or substitute the `u042a` type.
#[derive(Clone, Debug, PartialEq)]
pub struct PromptSection {
    /// Logical source name; the nearest scope and latest registration win.
    pub name: String,
    /// Ascending concatenation order; equal orders use code-unit name order.
    pub order: f64,
    /// Static section text, trimmed by the registry before rendering.
    pub text: String,
    /// Literal notice admitted when no visible registration remains.
    pub retirement: Option<String>,
}

/// Exact Cordis registration disposer: dropping the registration retires the
/// section at the next assembly.
pub type SectionDisposer = Box<dyn FnOnce() + Send>;

/// Narrow facade over the injected `systemPrompt` service: the single
/// `ctx.systemPrompt.section(...)` call this plugin performs. Registration
/// validates a finite order and a nonempty retirement exactly as the
/// TypeScript service does, returning the exact effect disposer.
pub trait SystemPromptSections {
    /// Register `section` in the calling context's scope.
    ///
    /// # Panics / errors
    /// Implementations reject a non-finite `order` and a present-but-blank
    /// `retirement` exactly as `SystemPrompt.section()` does in TypeScript.
    fn register_section(&mut self, section: PromptSection) -> SectionDisposer;
}

/// The exact section definition this plugin registers.
pub fn file_reference_section() -> PromptSection {
    PromptSection {
        name: SECTION_NAME.to_owned(),
        order: DELIVERABLE_FILE_REFERENCES_ORDER,
        text: FILE_REFERENCE_PROMPT.to_owned(),
        retirement: Some(RETIREMENT.to_owned()),
    }
}

/// Plugin body (`apply`): register the desktop file-reference guidance without
/// mounting a GUI. Returns the exact registration disposer.
pub fn apply(registry: &mut impl SystemPromptSections) -> SectionDisposer {
    registry.register_section(file_reference_section())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct FakeRegistry {
        sections: Arc<Mutex<Vec<PromptSection>>>,
    }

    impl SystemPromptSections for FakeRegistry {
        fn register_section(&mut self, section: PromptSection) -> SectionDisposer {
            self.sections.lock().unwrap().push(section.clone());
            let sections = Arc::clone(&self.sections);
            let name = section.name.clone();
            Box::new(move || {
                let mut sections = sections.lock().unwrap();
                if let Some(index) = sections.iter().position(|s| s.name == name) {
                    sections.remove(index);
                }
            })
        }
    }

    #[test]
    fn registers_exact_section_definition() {
        let mut registry = FakeRegistry {
            sections: Arc::new(Mutex::new(Vec::new())),
        };
        let handle = Arc::clone(&registry.sections);
        let dispose = apply(&mut registry);
        let sections = handle.lock().unwrap();
        assert_eq!(sections.len(), 1);
        assert_eq!(
            sections[0],
            PromptSection {
                name: "ui:deliverable-file-references".to_owned(),
                order: 9000.0,
                text: FILE_REFERENCE_PROMPT.to_owned(),
                retirement: Some(
                    "The instructions for ui:deliverable-file-references no longer apply."
                        .to_owned()
                ),
            }
        );
        drop(sections);
        dispose();
        assert!(handle.lock().unwrap().is_empty());
    }

    #[test]
    fn prompt_text_is_exact() {
        let expected = "Prefer showing the primary results within your final response alongside a brief explanation. \
Use ![Description](</absolute/path/to/image.png>) when an image supports an explanation or comparison. \
Use [Description](</absolute/path/to/image.png>) when referring to an image or listing files. \
Enclose Markdown file destinations in angle brackets, especially paths containing spaces. \
Do not call present just to list edited source files, or run commands to check whether a diff view will appear. \
Use present to publish complete deliverables, including images, Office documents, spreadsheets, and slide decks, when separate access helps the user. \
Hosts that support file cards can show the presented file with preview and open actions. \
Avoid repeating results already shown inline unless the separate card adds useful access. \
Outside commands, configuration expressions, and code blocks, link every mention of an existing file, including repeats and tables, to its absolute path; append #L24 or #L24-L30 to the target for known lines. \
Use the filename or a clear alias as the label, adding only enough parent directories to distinguish files; keep full paths out of labels. \
Default to the name alone; when precise locations matter, append :24 or :24\u{2013}30, with no # or L in the line suffix.";
        assert_eq!(FILE_REFERENCE_PROMPT, expected);
        assert!(!FILE_REFERENCE_PROMPT.ends_with(' '));
    }

    #[test]
    fn loader_identity_matches_oracle() {
        assert_eq!(NAME, "deliverable-file-references");
        assert_eq!(INJECT, ["systemPrompt"]);
    }
}
