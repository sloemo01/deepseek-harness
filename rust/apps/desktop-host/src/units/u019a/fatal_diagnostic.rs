//! Bounded Host failure details sent to the Desktop crash reporter.

/// Maximum characters carried by one fatal diagnostic, including truncation notice.
pub const MAX_FATAL_DIAGNOSTIC_CHARS: usize = 64 * 1024;
/// Original-error budget when startup metadata needs space in the same report.
pub const MAX_ORIGINAL_ERROR_CHARS: usize = 8 * 1024;
/// Startup entry details leave room for composition/provider observations.
pub const MAX_STARTUP_ENTRY_CHARS: usize = 8 * 1024;

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn truncate_chars(text: &str, max_chars: usize, notice: &str) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let byte_index = text
        .char_indices()
        .nth(max_chars)
        .map_or(text.len(), |(index, _)| index);
    let mut output = text[..floor_char_boundary(text, byte_index)].to_owned();
    output.push_str(notice);
    output
}

/// Explicit startup metadata selected for safe reporting. Configuration values
/// and arbitrary logger arguments are intentionally not represented here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartupDiagnosticMetadata {
    pub configuration_path: Option<String>,
    pub entries: Vec<String>,
    pub composition_available: bool,
    pub missing_services: Vec<String>,
    pub plugin_sources: Vec<String>,
    pub plugins: Vec<String>,
    pub omitted_plugins: usize,
    pub omitted_services: usize,
}

fn numbered_json_lines(values: &[String], source_index: bool) -> Vec<String> {
    values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            if source_index {
                format!(
                    "{{\"index\":{index},\"source\":{}}}",
                    dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| "null".into())
                )
            } else {
                value.clone()
            }
        })
        .collect()
}

/// Render selected startup sections in the order of the TypeScript reporter.
pub fn render_startup_sections(metadata: &StartupDiagnosticMetadata) -> Vec<String> {
    let mut sections = Vec::new();
    if let Some(path) = &metadata.configuration_path {
        sections.push(format!("Configuration file: {path}"));
    }
    let entries = metadata.entries.join("\n");
    sections.push("--- startup entries ---".to_owned());
    sections.push(truncate_chars(
        &entries,
        MAX_STARTUP_ENTRY_CHARS,
        &format!("\n… (startup entries truncated at {MAX_STARTUP_ENTRY_CHARS} characters)"),
    ));
    if metadata.composition_available {
        sections.push("--- startup composition ---".into());
        sections.push("Provider lists contain observed registrations only; an empty list means the provider is unknown.".into());
        sections.push(
            "Source identifies the Loader tree, not necessarily the overriding patch.".into(),
        );
        sections.push(format!(
            "Omitted plugin rows: {}; omitted missing-service observations: {}.",
            metadata.omitted_plugins, metadata.omitted_services
        ));
        sections.push("--- missing services ---".into());
        sections.extend(metadata.missing_services.clone());
        sections.push("--- plugin sources (sourceIndex) ---".into());
        sections.extend(numbered_json_lines(&metadata.plugin_sources, true));
        sections.push("--- plugins (inactive first) ---".into());
        sections.extend(metadata.plugins.clone());
    } else {
        sections.push("Startup composition diagnostic unavailable.".into());
    }
    sections
}

/// Bound the complete diagnostic with an explicit notice. `original` is the
/// already inspected original error; metadata sections are optional startup data.
pub fn format_fatal_diagnostic(
    original: &str,
    metadata: Option<&StartupDiagnosticMetadata>,
) -> String {
    let mut sections = Vec::new();
    let startup_sections = metadata.map(render_startup_sections).unwrap_or_default();
    if startup_sections.is_empty() || original.chars().count() <= MAX_ORIGINAL_ERROR_CHARS {
        sections.push(original.to_owned());
    } else {
        sections.push(truncate_chars(
            original,
            MAX_ORIGINAL_ERROR_CHARS,
            &format!("\n… (original error truncated at {MAX_ORIGINAL_ERROR_CHARS} characters)"),
        ));
    }
    sections.extend(startup_sections);
    let text = sections.join("\n");
    if text.chars().count() <= MAX_FATAL_DIAGNOSTIC_CHARS {
        return text;
    }
    let notice =
        format!("\n… (Host diagnostic truncated at {MAX_FATAL_DIAGNOSTIC_CHARS} characters)");
    let budget_chars = MAX_FATAL_DIAGNOSTIC_CHARS - notice.chars().count();
    let byte_index = text
        .char_indices()
        .nth(budget_chars)
        .map_or(text.len(), |(index, _)| index);
    text[..floor_char_boundary(&text, byte_index)].to_owned() + &notice
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_limit_includes_notice() {
        let text = format_fatal_diagnostic(&"x".repeat(70_000), None);
        assert!(text.chars().count() <= MAX_FATAL_DIAGNOSTIC_CHARS);
        assert!(text.contains("Host diagnostic truncated"));
    }

    #[test]
    fn multibyte_output_is_never_split() {
        let text = format_fatal_diagnostic(&"🙂".repeat(70_000), None);
        assert!(!text.ends_with('\u{fffd}'));
    }
}
