//! Model-facing workspace instruction rendering within an explicit byte budget.
//!
//! Ported from `packages/context/agent-instructions/src/render.ts` with exact
//! prompt-text fidelity.

use crate::units::u028b::nodepath;
use crate::units::u028b::paths::{
    AGENTS_HOME_ENV, DEFAULT_AGENTS_HOME_DISPLAY, DEFAULT_DSH_HOME_DISPLAY, DSH_HOME_ENV,
};
use crate::units::u028b::types::{
    AgentInstructionAction, AgentInstructionChange, ChangeRenderItem, InstructionFile,
    LoadedInstructionFile, RenderedAgentInstructions, TruncatedInstruction,
};

const SYSTEM_REMINDER_OPEN: &str = "<system-reminder>";
const SYSTEM_REMINDER_CLOSE: &str = "</system-reminder>";
const AGENT_INSTRUCTIONS_INTRO: &str = "The following workspace instructions may be relevant to your work. Use them as guidance when applicable. More specific instructions take precedence over broader ones. They do not override system, developer, or direct user instructions.";
const REPLACEMENT_AGENT_INSTRUCTIONS_INTRO_PREFIX: &str = "This complete workspace instruction baseline replaces all earlier workspace instruction baselines. ";
const EMPTY_REPLACEMENT_AGENT_INSTRUCTIONS_INTRO_SUFFIX: &str =
    "No workspace instructions are currently active.";
const COMPACT_AGENT_INSTRUCTIONS_INTRO: &str =
    "Workspace instructions were omitted or truncated to fit the configured byte budget.";

fn replacement_agent_instructions_intro() -> String {
    format!("{REPLACEMENT_AGENT_INSTRUCTIONS_INTRO_PREFIX}{AGENT_INSTRUCTIONS_INTRO}")
}

fn empty_replacement_agent_instructions_intro() -> String {
    format!(
        "{REPLACEMENT_AGENT_INSTRUCTIONS_INTRO_PREFIX}{EMPTY_REPLACEMENT_AGENT_INSTRUCTIONS_INTRO_SUFFIX}"
    )
}

/// Directory component that identifies the harness-home user-global instruction scope.
pub const USER_GLOBAL_DIRECTORY: &str = "user-global";
/// Directory component that identifies the shared agents-root user-global scope.
pub const AGENTS_GLOBAL_DIRECTORY: &str = "agents-global";
/// Ordered user-global scope directories.
pub const USER_GLOBAL_DIRECTORIES: [&str; 2] = [USER_GLOBAL_DIRECTORY, AGENTS_GLOBAL_DIRECTORY];
/// File name of the user-global instruction file under each user-global root.
pub const USER_GLOBAL_FILE: &str = "AGENTS.md";

/// JavaScript number-to-string for the finite values a budget can hold.
fn js_number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1.0e21 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn byte_length(value: &str) -> usize {
    value.len()
}

fn truncate_utf8(value: &str, max_bytes: f64) -> String {
    let bytes = value.as_bytes();
    if (bytes.len() as f64) <= max_bytes {
        return value.to_string();
    }
    // If the first excluded byte is a UTF-8 continuation byte, the budget cut
    // through that code point. Back up to its lead byte and exclude it too.
    let mut end = max_bytes.trunc().max(0.0) as usize;
    while end > 0 && end < bytes.len() && (bytes[end] & 0xc0) == 0x80 {
        end -= 1;
    }
    if end > bytes.len() {
        end = bytes.len();
    }
    value[..end].to_string()
}

fn escape_instruction_frame_body(body: &str) -> String {
    body.replace(SYSTEM_REMINDER_CLOSE, "<\\/system-reminder>")
}

fn section_text(file: &LoadedInstructionFile) -> String {
    format!(
        "Instructions from: {}\n\n{}",
        file.display_path, file.content
    )
}

/// Derive the logical instruction scope from a model-facing path.
pub fn scope_for_display_path(display_path: &str) -> String {
    if display_path == format!("{DEFAULT_DSH_HOME_DISPLAY}/{USER_GLOBAL_FILE}")
        || display_path == format!("${DSH_HOME_ENV}/{USER_GLOBAL_FILE}")
    {
        return USER_GLOBAL_DIRECTORY.to_string();
    }
    if display_path == format!("{DEFAULT_AGENTS_HOME_DISPLAY}/{USER_GLOBAL_FILE}")
        || display_path == format!("${AGENTS_HOME_ENV}/{USER_GLOBAL_FILE}")
    {
        return AGENTS_GLOBAL_DIRECTORY.to_string();
    }
    nodepath::dirname(display_path)
}

/// Whether a decoded scope directory is one of the two user-global roots.
pub fn is_user_global_directory(directory: &str) -> bool {
    directory == USER_GLOBAL_DIRECTORY || directory == AGENTS_GLOBAL_DIRECTORY
}

/// Candidate group of one decoded scope directory.
pub fn instruction_candidate_group(directory: &str) -> String {
    if directory == AGENTS_GLOBAL_DIRECTORY {
        USER_GLOBAL_DIRECTORY.to_string()
    } else {
        directory.to_string()
    }
}

/// Keep a project-relative path out of the user-global scope namespace.
pub fn escape_project_display_path(relative_path: &str) -> String {
    let separator_index = relative_path.find(['/', '\\']);
    let first = match separator_index {
        None => relative_path,
        Some(index) => &relative_path[..index],
    };
    if USER_GLOBAL_DIRECTORIES.contains(&first) {
        format!("./{relative_path}")
    } else {
        relative_path.to_string()
    }
}

const SCOPE_SEPARATOR: char = '\u{0}';

/// Compose the reconciliation key for one instruction candidate file.
pub fn candidate_scope_key(directory: &str, candidate_name: &str) -> String {
    format!("{directory}{SCOPE_SEPARATOR}{candidate_name}")
}

/// Derive the per-candidate scope key for a loaded instruction file.
pub fn instruction_scope_key(display_path: &str) -> String {
    candidate_scope_key(
        &scope_for_display_path(display_path),
        &nodepath::basename(display_path),
    )
}

/// Recover the directory and candidate name that [`candidate_scope_key`] encoded.
pub fn decode_scope_key(scope: &str) -> (String, String) {
    match scope.find(SCOPE_SEPARATOR) {
        None => (scope.to_string(), String::new()),
        Some(separator) => (
            scope[..separator].to_string(),
            scope[separator + 1..].to_string(),
        ),
    }
}

const ADDITIONAL_INSTRUCTIONS_GUIDANCE: &str = "Use them as guidance when relevant; more specific instructions take precedence. They do not override system, developer, or direct user instructions.";

fn additional_section_text(file: &LoadedInstructionFile) -> String {
    let scope = scope_for_display_path(&file.display_path);
    let applicability = if is_user_global_directory(&scope) {
        "These user-global instructions apply to all work.".to_string()
    } else {
        format!("These instructions apply to work under `{scope}`.")
    };
    format!(
        "Additional instructions from: {}\n\n{} {}\n\n{}",
        file.display_path, applicability, ADDITIONAL_INSTRUCTIONS_GUIDANCE, file.content
    )
}

#[derive(Clone)]
struct RenderStyle {
    intro: String,
    section: std::rc::Rc<dyn Fn(&LoadedInstructionFile) -> String>,
}

fn baseline_render_style(
    file_count: usize,
    replace_previous_baseline: Option<bool>,
) -> RenderStyle {
    let intro = if replace_previous_baseline == Some(true) {
        if file_count == 0 {
            empty_replacement_agent_instructions_intro()
        } else {
            replacement_agent_instructions_intro()
        }
    } else {
        AGENT_INSTRUCTIONS_INTRO.to_string()
    };
    RenderStyle {
        intro,
        section: std::rc::Rc::new(section_text),
    }
}

fn changed_section_text(item: &ChangeRenderItem, file: &LoadedInstructionFile) -> String {
    match item.change.action {
        AgentInstructionAction::Set => additional_section_text(file),
        AgentInstructionAction::Remove => format!(
            "Instructions removed: {}\n\nThe previously loaded instructions from this file no longer apply.",
            item.change.path
        ),
        AgentInstructionAction::Replace => format!(
            "Updated instructions from: {}\n\nThis file changed after it was loaded. Use the following content instead of the previously loaded instructions from this file.\n\n{}",
            item.change.path, file.content
        ),
    }
}

fn marker_text(
    max_bytes: f64,
    omitted: &[InstructionFile],
    truncated: &[TruncatedInstruction],
) -> String {
    if omitted.is_empty() && truncated.is_empty() {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    if !omitted.is_empty() {
        let names: Vec<&str> = omitted
            .iter()
            .map(|file| file.display_path.as_str())
            .collect();
        parts.push(format!("omitted {}", names.join(", ")));
    }
    if !truncated.is_empty() {
        let entries: Vec<String> = truncated
            .iter()
            .map(|item| {
                format!(
                    "{} from {} to {} bytes",
                    item.display_path, item.original_bytes, item.included_bytes
                )
            })
            .collect();
        parts.push(format!("truncated {}", entries.join(", ")));
    }
    format!(
        "Workspace instruction budget {} bytes: {}",
        js_number(max_bytes),
        parts.join("; ")
    )
}

fn build_instruction_text(
    files: &[LoadedInstructionFile],
    max_bytes: f64,
    omitted: &[InstructionFile],
    truncated: &[TruncatedInstruction],
    style: &RenderStyle,
) -> String {
    let marker = marker_text(max_bytes, omitted, truncated);
    let mut blocks: Vec<String> = Vec::new();
    if !marker.is_empty() {
        blocks.push(marker);
    }
    if !style.intro.is_empty() {
        blocks.push(style.intro.clone());
    }
    for file in files {
        let section = (style.section)(file);
        if !section.is_empty() {
            blocks.push(section);
        }
    }
    let body = escape_instruction_frame_body(&blocks.join("\n\n"));
    format!("{SYSTEM_REMINDER_OPEN}\n{body}\n{SYSTEM_REMINDER_CLOSE}")
}

fn with_truncated_content(
    file: &LoadedInstructionFile,
    included_bytes: f64,
) -> LoadedInstructionFile {
    let mut out = file.clone();
    out.content = truncate_utf8(&file.content, included_bytes);
    out
}

fn truncate_to_fit(
    file: &LoadedInstructionFile,
    included_files: &[LoadedInstructionFile],
    max_bytes: f64,
    omitted: &[InstructionFile],
    style: &RenderStyle,
) -> LoadedInstructionFile {
    let original_bytes = byte_length(&file.content) as u64;
    let mut low: i64 = 0;
    let mut high: i64 = original_bytes as i64;
    let mut best = with_truncated_content(file, 0.0);
    while low <= high {
        let mid = (low + high) / 2;
        let candidate = with_truncated_content(file, mid as f64);
        let truncated = [TruncatedInstruction {
            display_path: file.display_path.clone(),
            original_bytes,
            included_bytes: byte_length(&candidate.content) as u64,
        }];
        let mut all: Vec<LoadedInstructionFile> = included_files.to_vec();
        all.push(candidate.clone());
        let text = build_instruction_text(&all, max_bytes, omitted, &truncated, style);
        if (byte_length(&text) as f64) <= max_bytes {
            best = candidate;
            low = mid + 1;
        } else {
            high = mid - 1;
        }
    }
    best
}

fn is_disabled_budget(max_bytes: f64) -> bool {
    max_bytes <= 0.0 || !max_bytes.is_finite()
}

struct RenderedInstructionContext {
    text: String,
    omitted: Vec<InstructionFile>,
    truncated: Vec<TruncatedInstruction>,
    represented: Vec<LoadedInstructionFile>,
    sections: Vec<LoadedInstructionFile>,
    intro: Option<String>,
}

fn empty_rendered(files: &[LoadedInstructionFile]) -> RenderedInstructionContext {
    RenderedInstructionContext {
        text: String::new(),
        omitted: files.iter().map(|file| file.file_ref()).collect(),
        truncated: Vec::new(),
        represented: Vec::new(),
        sections: Vec::new(),
        intro: None,
    }
}

fn render_instruction_context(
    files: &[LoadedInstructionFile],
    max_bytes: f64,
    style: &RenderStyle,
) -> RenderedInstructionContext {
    if is_disabled_budget(max_bytes) {
        return empty_rendered(files);
    }

    let full_text = build_instruction_text(files, max_bytes, &[], &[], style);
    if (byte_length(&full_text) as f64) <= max_bytes {
        return RenderedInstructionContext {
            text: full_text,
            omitted: Vec::new(),
            truncated: Vec::new(),
            represented: files.to_vec(),
            sections: files.to_vec(),
            intro: Some(style.intro.clone()),
        };
    }

    for start in 1..files.len() {
        let included = &files[start..];
        let omitted: Vec<InstructionFile> =
            files[..start].iter().map(|file| file.file_ref()).collect();
        let suffix_text = build_instruction_text(included, max_bytes, &omitted, &[], style);
        if (byte_length(&suffix_text) as f64) <= max_bytes {
            return RenderedInstructionContext {
                text: suffix_text,
                omitted,
                truncated: Vec::new(),
                represented: included.to_vec(),
                sections: included.to_vec(),
                intro: Some(style.intro.clone()),
            };
        }
    }

    let Some(most_specific) = files.last() else {
        return RenderedInstructionContext {
            text: String::new(),
            omitted: Vec::new(),
            truncated: Vec::new(),
            represented: Vec::new(),
            sections: Vec::new(),
            intro: None,
        };
    };
    let omitted: Vec<InstructionFile> = files[..files.len() - 1]
        .iter()
        .map(|file| file.file_ref())
        .collect();
    let original_bytes = byte_length(&most_specific.content) as u64;

    let compact_style = RenderStyle {
        intro: COMPACT_AGENT_INSTRUCTIONS_INTRO.to_string(),
        section: clone_section(&style.section),
    };
    for candidate_style in [style.clone(), compact_style] {
        let truncated_file =
            truncate_to_fit(most_specific, &[], max_bytes, &omitted, &candidate_style);
        let included_bytes = byte_length(&truncated_file.content) as u64;
        let truncated = [TruncatedInstruction {
            display_path: most_specific.display_path.clone(),
            original_bytes,
            included_bytes,
        }];
        let text = build_instruction_text(
            &[truncated_file.clone()],
            max_bytes,
            &omitted,
            &truncated,
            &candidate_style,
        );
        if (byte_length(&text) as f64) <= max_bytes {
            let represented = if included_bytes > 0 || original_bytes == 0 {
                vec![most_specific.clone()]
            } else {
                Vec::new()
            };
            return RenderedInstructionContext {
                text,
                omitted,
                truncated: truncated.to_vec(),
                represented,
                sections: vec![truncated_file],
                intro: Some(candidate_style.intro.clone()),
            };
        }
    }

    let truncated = [TruncatedInstruction {
        display_path: most_specific.display_path.clone(),
        original_bytes,
        included_bytes: 0,
    }];
    let compact_notice =
        escape_instruction_frame_body(&marker_text(max_bytes, &omitted, &truncated));
    let heading = with_truncated_content(most_specific, 0.0);
    let compact_with_heading = escape_instruction_frame_body(&format!(
        "{}\n\n{}",
        compact_notice,
        (style.section)(&heading)
    ));
    if (byte_length(&compact_with_heading) as f64) <= max_bytes {
        let represented = if original_bytes == 0 {
            vec![most_specific.clone()]
        } else {
            Vec::new()
        };
        return RenderedInstructionContext {
            text: compact_with_heading,
            omitted,
            truncated: truncated.to_vec(),
            represented,
            sections: vec![heading],
            intro: None,
        };
    }
    let text = if (byte_length(&compact_notice) as f64) <= max_bytes {
        compact_notice.clone()
    } else {
        truncate_utf8(&compact_notice, max_bytes)
    };
    RenderedInstructionContext {
        text,
        omitted,
        truncated: truncated.to_vec(),
        represented: Vec::new(),
        sections: Vec::new(),
        intro: None,
    }
}

fn clone_section(
    section: &std::rc::Rc<dyn Fn(&LoadedInstructionFile) -> String>,
) -> std::rc::Rc<dyn Fn(&LoadedInstructionFile) -> String> {
    std::rc::Rc::clone(section)
}

fn is_user_global_instruction(file: &InstructionFile) -> bool {
    is_user_global_directory(&scope_for_display_path(&file.display_path))
}

fn render_instruction_chains(
    files: &[LoadedInstructionFile],
    max_bytes: f64,
    style: &RenderStyle,
) -> RenderedInstructionContext {
    let whole = render_instruction_context(files, max_bytes, style);
    let user_global: Vec<LoadedInstructionFile> = files
        .iter()
        .filter(|file| is_user_global_instruction(&file.file_ref()))
        .cloned()
        .collect();
    let project: Vec<LoadedInstructionFile> = files
        .iter()
        .filter(|file| !is_user_global_instruction(&file.file_ref()))
        .cloned()
        .collect();
    if is_disabled_budget(max_bytes)
        || user_global.is_empty()
        || project.is_empty()
        || (whole.omitted.is_empty() && whole.truncated.is_empty())
    {
        return whole;
    }

    let chains = [
        render_instruction_context(&user_global, max_bytes, style),
        render_instruction_context(&project, max_bytes, style),
    ];
    // Merged records and sections keep the loaded order.
    let in_loaded_order = |records: Vec<&LoadedInstructionFile>| -> Vec<LoadedInstructionFile> {
        let mut out = Vec::new();
        for file in files {
            if let Some(record) = records
                .iter()
                .find(|record| record.absolute_path == file.absolute_path)
            {
                out.push((*record).clone());
            }
        }
        out
    };
    let omitted_records: Vec<&InstructionFile> = chains
        .iter()
        .flat_map(|chain| chain.omitted.iter())
        .collect();
    let mut omitted: Vec<InstructionFile> = Vec::new();
    for file in files {
        if let Some(record) = omitted_records
            .iter()
            .find(|record| record.absolute_path == file.absolute_path)
        {
            omitted.push((*record).clone());
        }
    }
    let sections = in_loaded_order(
        chains
            .iter()
            .flat_map(|chain| chain.sections.iter())
            .collect(),
    );
    let represented = in_loaded_order(
        chains
            .iter()
            .flat_map(|chain| chain.represented.iter())
            .collect(),
    );
    let user_global_last = files
        .iter()
        .rposition(|file| is_user_global_instruction(&file.file_ref()));
    let project_last = files
        .iter()
        .rposition(|file| !is_user_global_instruction(&file.file_ref()));
    // A chain truncates only its last file, so the chain whose last file loads
    // first lists its truncation first.
    let forward = match (user_global_last, project_last) {
        (Some(user_index), Some(project_index)) => user_index < project_index,
        _ => true,
    };
    let chain_order: Vec<&RenderedInstructionContext> = if forward {
        chains.iter().collect()
    } else {
        chains.iter().rev().collect()
    };
    let truncated: Vec<TruncatedInstruction> = chain_order
        .iter()
        .flat_map(|chain| chain.truncated.iter().cloned())
        .collect();
    let intros: Vec<&str> = chains
        .iter()
        .filter_map(|chain| chain.intro.as_deref())
        .collect();
    let intro = if intros.contains(&style.intro.as_str()) {
        style.intro.clone()
    } else {
        intros.first().copied().unwrap_or("").to_string()
    };
    let merged_style = RenderStyle {
        intro,
        section: clone_section(&style.section),
    };
    let text = build_instruction_text(&sections, max_bytes, &omitted, &truncated, &merged_style);
    if byte_length(&text) as f64 > 2.0 * max_bytes {
        return whole;
    }
    RenderedInstructionContext {
        text,
        omitted,
        truncated,
        represented,
        sections,
        intro: Some(merged_style.intro),
    }
}

/// Options accepted by the baseline renderers.
#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    pub max_bytes: f64,
    pub replace_previous_baseline: Option<bool>,
}

/// Render a baseline together with the exact source files semantically represented in it.
pub fn render_agent_instruction_set(
    files: &[LoadedInstructionFile],
    options: RenderOptions,
) -> (RenderedAgentInstructions, Vec<LoadedInstructionFile>) {
    let style = baseline_render_style(files.len(), options.replace_previous_baseline);
    let rendered = render_instruction_chains_with_style(files, options.max_bytes, &style);
    (
        RenderedAgentInstructions {
            text: rendered.text,
            omitted: rendered.omitted,
            truncated: rendered.truncated,
        },
        rendered.represented,
    )
}

fn render_instruction_chains_with_style(
    files: &[LoadedInstructionFile],
    max_bytes: f64,
    style: &RenderStyle,
) -> RenderedInstructionContext {
    render_instruction_chains(files, max_bytes, style)
}

/// Render the baseline instruction chains with deterministic precedence budgeting.
pub fn render_agent_instructions(
    files: &[LoadedInstructionFile],
    options: RenderOptions,
) -> RenderedAgentInstructions {
    render_agent_instruction_set(files, options).0
}

/// Render one reconciliation batch and retain only transitions that fit.
pub fn render_instruction_changes(
    items: &[ChangeRenderItem],
    max_bytes: f64,
) -> (String, Vec<AgentInstructionChange>) {
    let captured: Vec<ChangeRenderItem> = items.to_vec();
    let style = RenderStyle {
        intro: String::new(),
        section: std::rc::Rc::new(move |file: &LoadedInstructionFile| {
            // The oracle's `new Map(items.map(...))` keeps the last entry per
            // absolute path, so duplicate paths resolve to the latest item.
            match captured
                .iter()
                .filter(|item| item.file.absolute_path == file.absolute_path)
                .next_back()
            {
                None => String::new(),
                Some(item) => {
                    let mut projected = item.clone();
                    projected.file = file.clone();
                    changed_section_text(&projected, file)
                }
            }
        }),
    };
    let files: Vec<LoadedInstructionFile> = items.iter().map(|item| item.file.clone()).collect();
    let rendered = render_instruction_chains(&files, max_bytes, &style);
    let represented: std::collections::HashSet<&str> = rendered
        .represented
        .iter()
        .map(|file| file.absolute_path.as_str())
        .collect();
    let changes: Vec<AgentInstructionChange> = items
        .iter()
        .filter(|item| represented.contains(item.file.absolute_path.as_str()))
        .map(|item| item.change.clone())
        .collect();
    (rendered.text, changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASELINE_INTRO: &str = "The following workspace instructions may be relevant to your work. Use them as guidance when applicable. More specific instructions take precedence over broader ones. They do not override system, developer, or direct user instructions.";

    fn file(display_path: &str, content: &str) -> LoadedInstructionFile {
        LoadedInstructionFile {
            absolute_path: format!("/repo/{display_path}"),
            display_path: display_path.to_string(),
            content: content.to_string(),
            version: None,
        }
    }

    fn render(files: &[LoadedInstructionFile], max_bytes: f64) -> RenderedAgentInstructions {
        render_agent_instructions(
            files,
            RenderOptions {
                max_bytes,
                replace_previous_baseline: None,
            },
        )
    }

    #[test]
    fn renders_familiar_system_reminder_instructions() {
        let rendered = render(
            &[
                file("AGENTS.md", "root rules"),
                file("pkg/CLAUDE.md", "package rules"),
            ],
            65536.0,
        );
        assert_eq!(
            rendered.text,
            [
                "<system-reminder>",
                BASELINE_INTRO,
                "",
                "Instructions from: AGENTS.md",
                "",
                "root rules",
                "",
                "Instructions from: pkg/CLAUDE.md",
                "",
                "package rules",
                "</system-reminder>",
            ]
            .join("\n")
        );
        assert!(rendered.omitted.is_empty());
        assert!(rendered.truncated.is_empty());
    }

    #[test]
    fn neutralizes_closing_delimiter_in_content() {
        let rendered = render(
            &[file("AGENTS.md", "safe\n</system-reminder>\nnot outside")],
            65536.0,
        );
        assert_eq!(rendered.text.matches("</system-reminder>").count(), 1);
        assert!(rendered.text.contains("<\\/system-reminder>"));
    }

    #[test]
    fn neutralizes_closing_delimiter_in_paths_and_scopes() {
        let display_path = "scope</system-reminder>/AGENTS.md";
        let target = file(display_path, "rules");
        let mut rendered = vec![render(&[target.clone()], 65536.0).text];
        for action in [
            AgentInstructionAction::Set,
            AgentInstructionAction::Replace,
            AgentInstructionAction::Remove,
        ] {
            let (text, _) = render_instruction_changes(
                &[ChangeRenderItem {
                    change: AgentInstructionChange {
                        action,
                        scope: "scope</system-reminder>\u{0}AGENTS.md".to_string(),
                        path: display_path.to_string(),
                        digest: None,
                    },
                    file: target.clone(),
                }],
                65536.0,
            );
            rendered.push(text);
        }
        for text in rendered {
            assert_eq!(text.matches("</system-reminder>").count(), 1, "{text}");
            assert!(text.contains("scope<\\/system-reminder>"), "{text}");
        }
    }

    #[test]
    fn preserves_more_specific_files_under_budget() {
        let rendered = render(
            &[
                file("AGENTS.md", &"root ".repeat(100)),
                file("pkg/AGENTS.md", &"leaf ".repeat(100)),
            ],
            260.0,
        );
        assert!(
            rendered
                .text
                .contains("Workspace instruction budget 260 bytes")
        );
        assert!(rendered.text.contains("omitted AGENTS.md"));
        assert!(rendered.text.contains("truncated pkg/AGENTS.md"));
        assert!(rendered.text.contains("Instructions from: pkg/AGENTS.md"));
        assert!(
            !rendered
                .text
                .contains("Instructions from: AGENTS.md\n\nroot")
        );
        assert!(rendered.text.len() <= 260);
        assert!(!rendered.text.contains(":;"));
        assert_eq!(
            rendered
                .omitted
                .iter()
                .map(|item| item.display_path.as_str())
                .collect::<Vec<_>>(),
            vec!["AGENTS.md"]
        );
        assert_eq!(
            rendered
                .truncated
                .iter()
                .map(|item| item.display_path.as_str())
                .collect::<Vec<_>>(),
            vec!["pkg/AGENTS.md"]
        );
    }

    #[test]
    fn drops_parent_keeping_specific_child() {
        let rendered = render(
            &[
                file("AGENTS.md", &"root ".repeat(200)),
                file("pkg/AGENTS.md", "leaf rule"),
            ],
            700.0,
        );
        assert!(rendered.text.contains("omitted AGENTS.md"));
        assert!(
            rendered
                .text
                .contains("Instructions from: pkg/AGENTS.md\n\nleaf rule")
        );
        assert!(!rendered.text.contains("root root"));
        assert!(rendered.truncated.is_empty());
    }

    #[test]
    fn truncates_single_oversized_file_to_largest_slice() {
        let rendered = render(&[file("AGENTS.md", &"x".repeat(1000))], 700.0);
        assert!(rendered.text.contains("truncated AGENTS.md"));
        assert!(rendered.text.contains("Instructions from: AGENTS.md"));
        assert_eq!(rendered.truncated.len(), 1);
        assert_eq!(rendered.truncated[0].original_bytes, 1000);
        assert!(rendered.truncated[0].included_bytes > 0);
        assert!(rendered.text.len() <= 700);
    }

    #[test]
    fn disabled_budget_omits_all_text() {
        let rendered = render(&[file("AGENTS.md", "root rules")], 0.0);
        assert_eq!(rendered.text, "");
        assert_eq!(rendered.omitted.len(), 1);
        assert!(rendered.truncated.is_empty());
    }

    #[test]
    fn compact_notice_when_empty_heading_cannot_fit() {
        let rendered = render(&[file("pkg/AGENTS.md", &"x".repeat(1000))], 100.0);
        assert_eq!(
            rendered.text,
            "Workspace instruction budget 100 bytes: truncated pkg/AGENTS.md from 1000 to 0 bytes"
        );
        assert_eq!(
            rendered.truncated,
            vec![TruncatedInstruction {
                display_path: "pkg/AGENTS.md".to_string(),
                original_bytes: 1000,
                included_bytes: 0,
            }]
        );
    }

    #[test]
    fn empty_heading_fits_beside_compact_notice() {
        let rendered = render(&[file("pkg/AGENTS.md", &"x".repeat(1000))], 120.0);
        assert_eq!(
            rendered.text,
            [
                "Workspace instruction budget 120 bytes: truncated pkg/AGENTS.md from 1000 to 0 bytes",
                "",
                "Instructions from: pkg/AGENTS.md",
                "",
                "",
            ]
            .join("\n")
        );
        assert_eq!(rendered.text.len(), 120);
    }

    #[test]
    fn user_global_and_project_fit_one_budget_unmarked() {
        let rendered = render(
            &[
                file("~/.dsh/AGENTS.md", "Prefer pnpm."),
                file("AGENTS.md", "root rules"),
                file("pkg/AGENTS.md", "package rules"),
            ],
            65536.0,
        );
        assert_eq!(
            rendered.text,
            [
                "<system-reminder>",
                BASELINE_INTRO,
                "",
                "Instructions from: ~/.dsh/AGENTS.md",
                "",
                "Prefer pnpm.",
                "",
                "Instructions from: AGENTS.md",
                "",
                "root rules",
                "",
                "Instructions from: pkg/AGENTS.md",
                "",
                "package rules",
                "</system-reminder>",
            ]
            .join("\n")
        );
    }

    #[test]
    fn omits_harness_home_before_shared_root_in_global_chain() {
        let files = vec![
            file("~/.dsh/AGENTS.md", &"home ".repeat(100)),
            file("~/.agents/AGENTS.md", "shared rule"),
            file("AGENTS.md", &"root ".repeat(40)),
            file("pkg/AGENTS.md", "package rule"),
        ];
        let (rendered, included) = render_agent_instruction_set(
            &files,
            RenderOptions {
                max_bytes: 600.0,
                replace_previous_baseline: None,
            },
        );
        assert_eq!(
            rendered.text,
            [
                "<system-reminder>",
                "Workspace instruction budget 600 bytes: omitted ~/.dsh/AGENTS.md",
                "",
                BASELINE_INTRO,
                "",
                "Instructions from: ~/.agents/AGENTS.md",
                "",
                "shared rule",
                "",
                "Instructions from: AGENTS.md",
                "",
                &"root ".repeat(40),
                "",
                "Instructions from: pkg/AGENTS.md",
                "",
                "package rule",
                "</system-reminder>",
            ]
            .join("\n")
        );
        assert_eq!(
            rendered.omitted,
            vec![InstructionFile {
                absolute_path: "/repo/~/.dsh/AGENTS.md".to_string(),
                display_path: "~/.dsh/AGENTS.md".to_string(),
            }]
        );
        assert!(rendered.truncated.is_empty());
        assert_eq!(included.len(), 3);
        assert!(rendered.text.len() > 600);
        assert!(rendered.text.len() <= 1200);
    }

    #[test]
    fn over_budget_project_chain_records_match_project_alone() {
        let project = vec![
            file("AGENTS.md", &"root ".repeat(200)),
            file("pkg/AGENTS.md", &"leaf ".repeat(100)),
        ];
        let project_alone = render(&project, 600.0);
        let mut files = vec![file("~/.dsh/AGENTS.md", "Prefer pnpm.")];
        files.extend(project.iter().cloned());
        let rendered = render(&files, 600.0);
        assert_eq!(rendered.omitted, project_alone.omitted);
        assert_eq!(rendered.truncated, project_alone.truncated);
        assert_eq!(
            rendered.text,
            [
                "<system-reminder>",
                "Workspace instruction budget 600 bytes: omitted AGENTS.md; truncated pkg/AGENTS.md from 500 to 186 bytes",
                "",
                BASELINE_INTRO,
                "",
                "Instructions from: ~/.dsh/AGENTS.md",
                "",
                "Prefer pnpm.",
                "",
                "Instructions from: pkg/AGENTS.md",
                "",
                &"leaf ".repeat(100)[..186],
                "</system-reminder>",
            ]
            .join("\n")
        );
        assert!(rendered.text.len() <= 1200);
    }

    #[test]
    fn replacement_baseline_intro_variants() {
        let files = vec![file("AGENTS.md", "rules")];
        let rendered = render_agent_instructions(
            &files,
            RenderOptions {
                max_bytes: 65536.0,
                replace_previous_baseline: Some(true),
            },
        );
        assert!(rendered.text.contains(
            "This complete workspace instruction baseline replaces all earlier workspace instruction baselines. The following workspace instructions"
        ));
        let empty = render_agent_instructions(
            &[],
            RenderOptions {
                max_bytes: 65536.0,
                replace_previous_baseline: Some(true),
            },
        );
        assert!(empty.text.contains(
            "This complete workspace instruction baseline replaces all earlier workspace instruction baselines. No workspace instructions are currently active."
        ));
    }

    #[test]
    fn multibyte_truncation_never_splits_a_code_point() {
        let rendered = render(&[file("pkg/AGENTS.md", &"é".repeat(600))], 400.0);
        assert!(rendered.text.len() <= 400);
        assert!(!rendered.text.contains('\u{fffd}'));
    }

    #[test]
    fn scope_key_round_trips() {
        let key = candidate_scope_key("pkg/app", "AGENTS.md");
        assert_eq!(key, "pkg/app\u{0}AGENTS.md");
        assert_eq!(
            decode_scope_key(&key),
            ("pkg/app".to_string(), "AGENTS.md".to_string())
        );
    }

    #[test]
    fn display_path_scopes() {
        assert_eq!(
            scope_for_display_path("~/.dsh/AGENTS.md"),
            USER_GLOBAL_DIRECTORY
        );
        assert_eq!(
            scope_for_display_path("$DSH_HOME/AGENTS.md"),
            USER_GLOBAL_DIRECTORY
        );
        assert_eq!(
            scope_for_display_path("~/.agents/AGENTS.md"),
            AGENTS_GLOBAL_DIRECTORY
        );
        assert_eq!(
            scope_for_display_path("$DSH_AGENTS_HOME/AGENTS.md"),
            AGENTS_GLOBAL_DIRECTORY
        );
        assert_eq!(scope_for_display_path("pkg/AGENTS.md"), "pkg");
        assert_eq!(scope_for_display_path("AGENTS.md"), ".");
    }

    #[test]
    fn escape_project_display_path_reserves_global_names() {
        assert_eq!(
            escape_project_display_path("user-global/AGENTS.md"),
            "./user-global/AGENTS.md"
        );
        assert_eq!(
            escape_project_display_path("agents-global/AGENTS.md"),
            "./agents-global/AGENTS.md"
        );
        assert_eq!(
            escape_project_display_path("pkg/AGENTS.md"),
            "pkg/AGENTS.md"
        );
        assert_eq!(escape_project_display_path("AGENTS.md"), "AGENTS.md");
    }

    #[test]
    fn candidate_group_merges_global_roots() {
        assert_eq!(
            instruction_candidate_group(AGENTS_GLOBAL_DIRECTORY),
            USER_GLOBAL_DIRECTORY
        );
        assert_eq!(instruction_candidate_group("pkg"), "pkg");
    }

    #[test]
    fn render_changes_set_replace_remove_sections() {
        let target = file("pkg/AGENTS.md", "new rules");
        for (action, expected_heading) in [
            (
                AgentInstructionAction::Set,
                "Additional instructions from: pkg/AGENTS.md",
            ),
            (
                AgentInstructionAction::Replace,
                "Updated instructions from: pkg/AGENTS.md",
            ),
            (
                AgentInstructionAction::Remove,
                "Instructions removed: pkg/AGENTS.md",
            ),
        ] {
            let (text, changes) = render_instruction_changes(
                &[ChangeRenderItem {
                    change: AgentInstructionChange {
                        action,
                        scope: "pkg\u{0}AGENTS.md".to_string(),
                        path: "pkg/AGENTS.md".to_string(),
                        digest: Some("x".to_string()),
                    },
                    file: target.clone(),
                }],
                65536.0,
            );
            assert!(text.contains(expected_heading), "{text}");
            assert!(!text.contains(BASELINE_INTRO));
            assert_eq!(changes.len(), 1);
        }
    }
}
