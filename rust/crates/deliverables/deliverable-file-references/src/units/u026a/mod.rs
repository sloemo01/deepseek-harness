//! Migration unit `u026a`: desktop file-reference system-prompt guidance.
//!
//! Port of `packages/deliverables/deliverable-file-references/src/index.ts`: a
//! function plugin that registers one static system-prompt section teaching
//! clients how to reference primary outputs and existing files. The plugin
//! mounts no GUI and contributes no tools, contexts, or variables.
//!
//! Registrations go through the production system-prompt service
//! (`dsh-core-system-prompt` unit `u042a`) with the owner-resolved
//! `SECTION_ORDERS.DELIVERABLE_FILE_REFERENCES` placement.

use dsh_cordis::{Context, Plugin};
use dsh_core_scope::units::u041a::ScopeKey;
use dsh_core_system_prompt::units::u042a::{PromptSection, SystemPrompt};
use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::async_trait;

/// Stable Loader identity (`export const name`).
pub const NAME: &str = "deliverable-file-references";

/// Required services (`export const inject`), in declaration order.
pub const INJECT: [&str; 1] = ["systemPrompt"];

/// Registered section name (`name` field of the section definition).
pub const SECTION_NAME: &str = "ui:deliverable-file-references";

/// Owner-table key for the centrally allocated placement, resolved through the
/// production registry's `getSectionOrder` at registration time.
pub const ORDER_KEY: &str = "DELIVERABLE_FILE_REFERENCES";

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

/// Plugin body (`apply`): register the desktop file-reference guidance in the
/// mounting context's scope without mounting a GUI. The registration is owned
/// by the context's effect bag, so unloading this plugin withdraws exactly
/// this section and reveals any shadowed definition.
pub fn apply(ctx: &Context) -> Result<()> {
    apply_with_scope(ctx, None)
}

/// [`apply`] with an explicit registration scope (the Rust fiber does not yet
/// carry scope identity on the context).
pub fn apply_with_scope(ctx: &Context, scope: Option<ScopeKey>) -> Result<()> {
    let service = ctx
        .get::<SystemPrompt>("systemPrompt")
        .ok_or_else(|| anyhow!("systemPrompt service is unavailable"))?;
    let order = service
        .get_section_order(ORDER_KEY)
        .ok_or_else(|| anyhow!("unknown prompt section order key \"{ORDER_KEY}\""))?;
    service
        .section(
            ctx,
            scope,
            PromptSection {
                name: SECTION_NAME.to_owned(),
                order,
                text: dsh_core_system_prompt::units::u042a::ContributionText::Static(
                    FILE_REFERENCE_PROMPT.to_owned(),
                ),
                interpolate: None,
                complete: None,
                replacement: None,
                retirement: Some(RETIREMENT.to_owned()),
            },
        )
        .map_err(|error| anyhow!("{error}"))?;
    Ok(())
}

/// Function-plugin mounting form for Loader composition.
pub struct DeliverableFileReferences;

#[async_trait]
impl Plugin for DeliverableFileReferences {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        apply(ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use dsh_cordis::Runtime;
    use dsh_core_system_prompt::units::u042a::render_prompt;
    use dsh_prelude::futures::executor::block_on;

    struct Provider(SystemPrompt);

    #[async_trait]
    impl Plugin for Provider {
        fn name(&self) -> &'static str {
            "system-prompt"
        }

        async fn apply(&self, ctx: &Context) -> Result<()> {
            ctx.provide("systemPrompt", Arc::new(self.0.clone()))?;
            Ok(())
        }
    }

    #[test]
    fn registers_exact_section_through_real_loader_composition() {
        block_on(async {
            let service = SystemPrompt::new();
            let mut runtime = Runtime::new();
            runtime.mount(&Provider(service.clone())).await.unwrap();
            runtime.mount(&DeliverableFileReferences).await.unwrap();

            let assembly = service.assemble(None).unwrap();
            assert_eq!(assembly.sections.len(), 1);
            let section = &assembly.sections[0];
            assert_eq!(section.name, "ui:deliverable-file-references");
            assert_eq!(
                section.order,
                service
                    .get_section_order("DELIVERABLE_FILE_REFERENCES")
                    .unwrap()
            );
            assert_eq!(section.order, 9000);
            assert_eq!(section.text, FILE_REFERENCE_PROMPT);
            assert_eq!(
                render_prompt(&assembly).unwrap(),
                FILE_REFERENCE_PROMPT.trim()
            );

            // Unload withdraws exactly this plugin's registration.
            runtime.shutdown().await;
            assert!(service.assemble(None).unwrap().sections.is_empty());
        });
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
