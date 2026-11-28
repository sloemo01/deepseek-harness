//! Model context for an agent that can inspect and extend the DeepSeek
//! Harness serving its Web GUI.
//!
//! Rust port of `packages/context/harness-dev-context/src/index.ts`. The
//! plugin registers path- and URL-free prompt sections and states the current
//! implementation checkout and Web GUI URL as runtime context. A Session
//! whose admitted prompt holds the paragraphs that embedded those values
//! keeps them verbatim, so resuming it never rewrites its logged prompt.
//!
//! Cross-lane facades: the cordis wiring (systemPrompt sections, projection
//! registration, webApp URL) belongs to the integration layer; this unit owns
//! the exact prompt text, the legacy-paragraph extraction, and the
//! `harnessDevLegacyPrompt` projection fold.

/// Cordis plugin name.
pub const NAME: &str = "harness-dev-context";

/// Prompt-section and runtime-context name for the implementation checkout.
pub const HARNESS_SOURCE: &str = "harness:source";

/// Prompt-section and runtime-context name for the Web GUI orientation and
/// its URL.
pub const WEB_SURFACE: &str = "app:web-surface";

/// Host-only projection key of the value-bearing paragraphs a Session
/// admitted.
pub const LEGACY_PROMPT_KEY: &str = "harnessDevLegacyPrompt";

pub const HARNESS_SOURCE_GUIDANCE: &str = "The checkout location and current working directory are separate values and may differ; never infer the working directory from the checkout path. Use pwd to determine the current working directory. Use this checkout only to inspect or extend DSH itself.";

/// Prompt-section text for the implementation checkout.
pub fn harness_source_prompt() -> String {
    format!(
        "The runtime context names the DeepSeek Harness implementation checkout. {HARNESS_SOURCE_GUIDANCE}"
    )
}

pub const WEB_SURFACE_GUIDANCE: &str = "When the user refers to \"this page\", \"this GUI\", or \"this app\" without naming another target, they mean this GUI. The browser provides no implicit DOM, route, or screenshot context. The client-plugin HMR receiver is active, but client-plugin changes reload without a refresh only while `pnpm run dev:web` is also running from this same checkout to rebuild their bundles; verify that watcher before promising automatic updates. Every other change — the apps/web shell and plain packages — requires rebuilding the affected Web artifacts and verifying this existing URL after a page refresh. Starting another server does not update this GUI. The apps/web Vite entry builds the shell but is not a standalone application because only dsh web injects window.__DSH_BOOT__. Do not start a replacement server unless the user asks; if one is needed, use a managed background job and verify its exact URL.";

/// Prompt-section text for the Web GUI orientation.
pub fn web_surface_prompt() -> String {
    format!(
        "You are interacting with the user through the DeepSeek Harness Web GUI whose URL the runtime context names. {WEB_SURFACE_GUIDANCE}"
    )
}

/// Runtime-context value naming the implementation checkout.
pub fn harness_source_context(source_root: &str) -> String {
    format!(
        "Current DeepSeek Harness implementation checkout: {}.",
        dsh_prelude::serde_json::to_string(&source_root).expect("serialization is total")
    )
}

/// Runtime-context value naming the Web GUI URL.
pub fn web_surface_context(advertised_url: &str) -> String {
    format!(
        "Current DeepSeek Harness Web GUI URL: {}.",
        dsh_prelude::serde_json::to_string(&advertised_url).expect("serialization is total")
    )
}

/// Fixed text around the value in each legacy paragraph, frozen as those
/// releases rendered it.
pub const LEGACY_SOURCE_PREFIX: &str = "The DeepSeek Harness implementation checkout is at ";
pub const LEGACY_SOURCE_SUFFIX: &str = ". The checkout location and current working directory are separate values and may differ; never infer the working directory from this path. Use pwd to determine the current working directory. Use this checkout only to inspect or extend DSH itself.";
pub const LEGACY_WEB_PREFIX: &str =
    "You are interacting with the user through the DeepSeek Harness Web GUI at ";
pub const LEGACY_WEB_SUFFIX: &str = concat!(
    ". When the user refers to \"this page\", \"this GUI\", or \"this app\" without naming another target, they mean this GUI. ",
    "The browser provides no implicit DOM, route, or screenshot context. ",
    "The client-plugin HMR receiver is active, but client-plugin changes reload without a refresh only while ",
    "`pnpm run dev:web` is also running from this same checkout to rebuild their bundles; verify that watcher before promising automatic updates. ",
    "Every other change — the apps/web shell and plain packages — requires rebuilding the affected Web artifacts and verifying this existing URL after a page refresh. ",
    "Starting another server does not update this GUI. ",
    "The apps/web Vite entry builds the shell but is not a standalone application because only dsh web injects window.__DSH_BOOT__. ",
    "Do not start a replacement server unless the user asks; if one is needed, use a managed background job and verify its exact URL."
);

/// The complete single-line paragraph between `prefix` and `suffix`, or
/// `None` when the prompt has none.
pub fn legacy_paragraph(prompt: &str, prefix: &str, suffix: &str) -> Option<String> {
    let start = prompt.find(prefix)?;
    let end = prompt[start + prefix.len()..]
        .find(suffix)
        .map(|i| start + prefix.len() + i)?;
    let paragraph = &prompt[start..end + suffix.len()];
    if paragraph.contains('\n') {
        return None;
    }
    Some(paragraph.to_string())
}

/// Value-bearing paragraphs of the latest nonempty system prompt a Session
/// committed; `None` where it has none.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LegacyPrompt {
    pub source: Option<String>,
    pub web: Option<String>,
}

/// One system-prompt section reference inside a `system/message` event.
pub struct PromptSectionFact<'a> {
    pub name: &'a str,
    /// `retired` sections clear their paragraph.
    pub retired: bool,
    /// Text of the section's content block.
    pub text: &'a str,
}

/// The `harnessDevLegacyPrompt` projection fold (stateVersion 2). Preserve
/// legacy paragraphs until that section explicitly changes or retires.
///
/// * `sections_present` — whether the message metadata carries a sections
///   array; without one the whole message text is scanned.
/// * `reset` — metadata reset flag clearing both paragraphs.
/// * `full_text` — concatenated text blocks of the message.
pub fn fold_legacy_prompt(
    state: &LegacyPrompt,
    sections_present: bool,
    reset: bool,
    sections: &[PromptSectionFact],
    full_text: &str,
) -> LegacyPrompt {
    if !sections_present {
        if full_text.is_empty() {
            return state.clone();
        }
        let source = legacy_paragraph(full_text, LEGACY_SOURCE_PREFIX, LEGACY_SOURCE_SUFFIX);
        let web = legacy_paragraph(full_text, LEGACY_WEB_PREFIX, LEGACY_WEB_SUFFIX);
        if source == state.source && web == state.web {
            return state.clone();
        }
        return LegacyPrompt { source, web };
    }
    let mut source = if reset { None } else { state.source.clone() };
    let mut web = if reset { None } else { state.web.clone() };
    for section in sections {
        if section.name != HARNESS_SOURCE && section.name != WEB_SURFACE {
            continue;
        }
        if section.retired {
            if section.name == HARNESS_SOURCE {
                source = None;
            } else {
                web = None;
            }
            continue;
        }
        let paragraph = if section.name == HARNESS_SOURCE {
            legacy_paragraph(section.text, LEGACY_SOURCE_PREFIX, LEGACY_SOURCE_SUFFIX)
        } else {
            legacy_paragraph(section.text, LEGACY_WEB_PREFIX, LEGACY_WEB_SUFFIX)
        };
        if section.name == HARNESS_SOURCE {
            source = paragraph;
        } else {
            web = paragraph;
        }
    }
    if source == state.source && web == state.web {
        return state.clone();
    }
    LegacyPrompt { source, web }
}

/// Section text resolution: an admitted legacy paragraph wins over the
/// current prompt, so a resumed Session never rewrites its logged prompt.
pub fn section_text(admitted: Option<&String>, current: &str) -> String {
    admitted.cloned().unwrap_or_else(|| current.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_legacy_paragraph() {
        let prompt =
            format!("intro\n{LEGACY_SOURCE_PREFIX}/tmp/checkout{LEGACY_SOURCE_SUFFIX}\noutro");
        let paragraph =
            legacy_paragraph(&prompt, LEGACY_SOURCE_PREFIX, LEGACY_SOURCE_SUFFIX).expect("found");
        assert!(paragraph.starts_with(LEGACY_SOURCE_PREFIX));
        assert!(paragraph.ends_with(LEGACY_SOURCE_SUFFIX));
        assert!(paragraph.contains("/tmp/checkout"));
        assert!(
            legacy_paragraph("nothing here", LEGACY_SOURCE_PREFIX, LEGACY_SOURCE_SUFFIX).is_none()
        );
    }

    #[test]
    fn fold_preserves_and_retires() {
        let initial = LegacyPrompt::default();
        let text = format!("{LEGACY_SOURCE_PREFIX}/x{LEGACY_SOURCE_SUFFIX}");
        let folded = fold_legacy_prompt(&initial, false, false, &[], &text);
        assert!(folded.source.is_some());
        assert!(folded.web.is_none());
        // Unrelated change leaves state untouched.
        let again = fold_legacy_prompt(&folded, false, false, &[], &text);
        assert_eq!(again, folded);
        // Retirement clears the paragraph.
        let retired = fold_legacy_prompt(
            &folded,
            true,
            true,
            &[PromptSectionFact {
                name: HARNESS_SOURCE,
                retired: true,
                text: "",
            }],
            "",
        );
        assert!(retired.source.is_none());
    }

    #[test]
    fn context_values_are_json_quoted() {
        assert_eq!(
            harness_source_context("/tmp/dsh"),
            "Current DeepSeek Harness implementation checkout: \"/tmp/dsh\"."
        );
    }
}
