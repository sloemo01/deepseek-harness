//! Workspace instruction projection: discovers AGENTS.md-style instruction
//! files, renders them into byte-budgeted `<system-reminder>` frames, and
//! reconciles changes over the session.
//!
//! Rust port of `packages/context/agent-instructions/src/{render,config,digest,
//! files,state}.ts`. The agent-loop reconciliation runtime belongs to the
//! composition layer; this unit owns the exact rendering contract: scope
//! keys, intro prose, byte budgets, truncation, and frame escaping.

use std::path::Path;

pub const SYSTEM_REMINDER_OPEN: &str = "<system-reminder>";
pub const SYSTEM_REMINDER_CLOSE: &str = "</system-reminder>";

pub const AGENT_INSTRUCTIONS_INTRO: &str = "The following workspace instructions may be relevant to your work. Use them as guidance when applicable. More specific instructions take precedence over broader ones. They do not override system, developer, or direct user instructions.";
pub const REPLACEMENT_AGENT_INSTRUCTIONS_INTRO: &str = "This complete workspace instruction baseline replaces all earlier workspace instruction baselines. The following workspace instructions may be relevant to your work. Use them as guidance when applicable. More specific instructions take precedence over broader ones. They do not override system, developer, or direct user instructions.";
pub const EMPTY_REPLACEMENT_AGENT_INSTRUCTIONS_INTRO: &str = "This complete workspace instruction baseline replaces all earlier workspace instruction baselines. No workspace instructions are currently active.";
pub const COMPACT_AGENT_INSTRUCTIONS_INTRO: &str =
    "Workspace instructions were omitted or truncated to fit the configured byte budget.";
pub const ADDITIONAL_INSTRUCTIONS_GUIDANCE: &str = "Use them as guidance when relevant; more specific instructions take precedence. They do not override system, developer, or direct user instructions.";

/// Directory component identifying the harness-home user-global scope.
pub const USER_GLOBAL_DIRECTORY: &str = "user-global";
/// Directory component identifying the shared agents-home global scope.
pub const AGENTS_GLOBAL_DIRECTORY: &str = "agents-global";
pub const USER_GLOBAL_FILE: &str = "AGENTS.md";
pub const DEFAULT_DSH_HOME_DISPLAY: &str = "~/.dsh";
pub const DEFAULT_AGENTS_HOME_DISPLAY: &str = "~/.agents";
pub const DSH_HOME_ENV: &str = "DSH_HOME";
pub const AGENTS_HOME_ENV: &str = "DSH_AGENTS_HOME";

/// One instruction file's identity plus content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedInstructionFile {
    pub absolute_path: String,
    pub display_path: String,
    pub content: String,
}

/// Byte-accounting record for one truncated instruction file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TruncatedInstruction {
    pub display_path: String,
    pub original_bytes: usize,
    pub included_bytes: usize,
}

/// Model-facing text plus omitted and truncated source records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedAgentInstructions {
    pub text: String,
    pub omitted: Vec<(String, String)>, // (absolutePath, displayPath)
    pub truncated: Vec<TruncatedInstruction>,
    /// Files whose sections the text holds, in text order.
    pub represented: Vec<LoadedInstructionFile>,
}

/// Truncate to at most `max_bytes` without splitting a UTF-8 code point.
pub fn truncate_utf8(value: &str, max_bytes: usize) -> String {
    let bytes = value.as_bytes();
    if bytes.len() <= max_bytes {
        return value.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && (bytes[end] & 0xc0) == 0x80 {
        end -= 1;
    }
    // `end` now lands on a boundary (or 0); lossy is safe because the cut is
    // boundary-aligned by the loop above.
    String::from_utf8_lossy(&bytes[..end]).to_string()
}

/// Frame-body escaping: an instruction body cannot close the frame early.
pub fn escape_instruction_frame_body(body: &str) -> String {
    body.replace(SYSTEM_REMINDER_CLOSE, "<\\/system-reminder>")
}

/// Scope of one display path: user-global directories by home display
/// spelling, otherwise the file's own directory.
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
    Path::new(display_path)
        .parent()
        .map(|parent| parent.display().to_string())
        .unwrap_or_default()
}

pub fn is_user_global_directory(directory: &str) -> bool {
    directory == USER_GLOBAL_DIRECTORY || directory == AGENTS_GLOBAL_DIRECTORY
}

/// The agents-global scope shares the user-global candidate group.
pub fn instruction_candidate_group(directory: &str) -> String {
    if directory == AGENTS_GLOBAL_DIRECTORY {
        USER_GLOBAL_DIRECTORY.to_string()
    } else {
        directory.to_string()
    }
}

const SCOPE_SEPARATOR: char = '\u{0}';

/// Opaque reconciliation key for one directory/name candidate.
pub fn candidate_scope_key(directory: &str, candidate_name: &str) -> String {
    format!("{directory}{SCOPE_SEPARATOR}{candidate_name}")
}

pub fn instruction_scope_key(display_path: &str) -> String {
    let scope = scope_for_display_path(display_path);
    let name = Path::new(display_path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    candidate_scope_key(&scope, &name)
}

/// Decode one scope key back into its parts.
pub fn decode_scope_key(scope: &str) -> (String, String) {
    match scope.find(SCOPE_SEPARATOR) {
        None => (scope.to_string(), String::new()),
        Some(separator) => (
            scope[..separator].to_string(),
            scope[separator + 1..].to_string(),
        ),
    }
}

/// A project display path whose first segment collides with a reserved
/// user-global scope directory is escaped with `./`.
pub fn escape_project_display_path(relative_path: &str) -> String {
    let first = relative_path
        .split(['/', '\\'])
        .next()
        .unwrap_or(relative_path);
    if first == USER_GLOBAL_DIRECTORY || first == AGENTS_GLOBAL_DIRECTORY {
        format!("./{relative_path}")
    } else {
        relative_path.to_string()
    }
}

/// One baseline section.
pub fn section_text(file: &LoadedInstructionFile) -> String {
    format!(
        "Instructions from: {}\n\n{}",
        file.display_path, file.content
    )
}

/// One additional-file section with its applicability sentence.
pub fn additional_section_text(file: &LoadedInstructionFile) -> String {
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

/// Change actions reconciled over the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentInstructionChange {
    pub action: String, // "set" | "replace" | "remove"
    pub scope: String,
    pub path: String,
    pub digest: Option<String>,
}

/// The removal/update section prose.
pub fn changed_section_text(
    change: &AgentInstructionChange,
    file: &LoadedInstructionFile,
) -> String {
    match change.action.as_str() {
        "set" => additional_section_text(file),
        "remove" => format!(
            "Instructions removed: {}\n\nThe previously loaded instructions from this file no longer apply.",
            change.path
        ),
        _ => format!(
            "Updated instructions from: {}\n\nThis file changed after it was loaded. Use the following content instead of the previously loaded instructions from this file.\n\n{}",
            change.path, file.content
        ),
    }
}

/// The budget marker sentence, exact shape.
pub fn marker_text(
    max_bytes: usize,
    omitted: &[(String, String)],
    truncated: &[TruncatedInstruction],
) -> String {
    if omitted.is_empty() && truncated.is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    if !omitted.is_empty() {
        parts.push(format!(
            "omitted {}",
            omitted
                .iter()
                .map(|(_, display)| display.clone())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !truncated.is_empty() {
        parts.push(format!(
            "truncated {}",
            truncated
                .iter()
                .map(|item| format!(
                    "{} from {} to {} bytes",
                    item.display_path, item.original_bytes, item.included_bytes
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    format!(
        "Workspace instruction budget {max_bytes} bytes: {}",
        parts.join("; ")
    )
}

/// Frame the joined body in one `<system-reminder>` pair.
pub fn build_instruction_text(
    blocks: &[String],
    max_bytes: usize,
    omitted: &[(String, String)],
    truncated: &[TruncatedInstruction],
) -> String {
    let marker = marker_text(max_bytes, omitted, truncated);
    let mut body: Vec<String> = Vec::new();
    if !marker.is_empty() {
        body.push(marker);
    }
    body.extend(blocks.iter().filter(|block| !block.is_empty()).cloned());
    format!(
        "{}\n{}\n{}",
        SYSTEM_REMINDER_OPEN,
        escape_instruction_frame_body(&body.join("\n\n")),
        SYSTEM_REMINDER_CLOSE
    )
}

/// The baseline intro selection.
pub fn baseline_intro(file_count: usize, replace_previous_baseline: bool) -> &'static str {
    if !replace_previous_baseline {
        AGENT_INSTRUCTIONS_INTRO
    } else if file_count == 0 {
        EMPTY_REPLACEMENT_AGENT_INSTRUCTIONS_INTRO
    } else {
        REPLACEMENT_AGENT_INSTRUCTIONS_INTRO
    }
}

/// Render the baseline instruction set within the byte budget: full text
/// first, then oldest-first omission suffixes, then binary-search truncation
/// of the leading retained file. A non-positive or disabled budget yields
/// empty text with every file omitted.
pub fn render_agent_instructions(
    files: &[LoadedInstructionFile],
    max_bytes: usize,
    intro: &str,
) -> RenderedAgentInstructions {
    if max_bytes == 0 {
        return RenderedAgentInstructions {
            text: String::new(),
            omitted: files
                .iter()
                .map(|f| (f.absolute_path.clone(), f.display_path.clone()))
                .collect(),
            truncated: Vec::new(),
            represented: Vec::new(),
        };
    }
    let render = |included: &[LoadedInstructionFile],
                  omitted: &[(String, String)],
                  truncated: &[TruncatedInstruction]|
     -> String {
        let mut blocks = vec![intro.to_string()];
        blocks.extend(included.iter().map(section_text));
        build_instruction_text(&blocks, max_bytes, omitted, truncated)
    };
    let full = render(files, &[], &[]);
    if full.len() <= max_bytes {
        return RenderedAgentInstructions {
            text: full,
            omitted: Vec::new(),
            truncated: Vec::new(),
            represented: files.to_vec(),
        };
    }
    // Oldest-first omission suffixes.
    for start in 1..files.len() {
        let included = &files[start..];
        let omitted: Vec<(String, String)> = files[..start]
            .iter()
            .map(|f| (f.absolute_path.clone(), f.display_path.clone()))
            .collect();
        let text = render(included, &omitted, &[]);
        if text.len() <= max_bytes {
            return RenderedAgentInstructions {
                text,
                omitted,
                truncated: Vec::new(),
                represented: included.to_vec(),
            };
        }
    }
    // Truncate the last file binary-search style with the omission marker.
    if files.is_empty() {
        return RenderedAgentInstructions {
            text: String::new(),
            omitted: Vec::new(),
            truncated: Vec::new(),
            represented: Vec::new(),
        };
    }
    let last = files.last().expect("non-empty");
    let omitted: Vec<(String, String)> = files[..files.len() - 1]
        .iter()
        .map(|f| (f.absolute_path.clone(), f.display_path.clone()))
        .collect();
    let original_bytes = last.content.len();
    let mut low = 0usize;
    let mut high = original_bytes;
    let mut best = 0usize;
    while low <= high {
        let mid = (low + high) / 2;
        let candidate = LoadedInstructionFile {
            content: truncate_utf8(&last.content, mid),
            ..last.clone()
        };
        let truncated = vec![TruncatedInstruction {
            display_path: last.display_path.clone(),
            original_bytes,
            included_bytes: candidate.content.len(),
        }];
        let text = render(&[candidate], &omitted, &truncated);
        if text.len() <= max_bytes {
            best = mid;
            low = mid + 1;
        } else {
            if mid == 0 {
                break;
            }
            high = mid - 1;
        }
    }
    let candidate = LoadedInstructionFile {
        content: truncate_utf8(&last.content, best),
        ..last.clone()
    };
    let truncated = vec![TruncatedInstruction {
        display_path: last.display_path.clone(),
        original_bytes,
        included_bytes: candidate.content.len(),
    }];
    let text = render(&[candidate.clone()], &omitted, &truncated);
    RenderedAgentInstructions {
        text,
        omitted,
        truncated,
        represented: vec![candidate],
    }
}

/// Trimmed-content digest identity used in change reconciliation (a stable
/// byte count plus leading checksum shape — the exact hash belongs to the
/// integration layer's digest module).
pub fn trimmed_instruction_digest(content: &str) -> String {
    let trimmed = content.trim();
    // FNV-1a over the trimmed bytes: deterministic, stable across runs.
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in trimmed.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, content: &str) -> LoadedInstructionFile {
        LoadedInstructionFile {
            absolute_path: path.to_string(),
            display_path: path.to_string(),
            content: content.to_string(),
        }
    }

    #[test]
    fn intro_selection_and_sections() {
        assert_eq!(
            baseline_intro(0, true),
            EMPTY_REPLACEMENT_AGENT_INSTRUCTIONS_INTRO
        );
        assert_eq!(
            baseline_intro(2, true),
            REPLACEMENT_AGENT_INSTRUCTIONS_INTRO
        );
        assert_eq!(baseline_intro(2, false), AGENT_INSTRUCTIONS_INTRO);
        let section = section_text(&file("/w/AGENTS.md", "do things"));
        assert_eq!(section, "Instructions from: /w/AGENTS.md\n\ndo things");
    }

    #[test]
    fn scope_keys_roundtrip() {
        assert_eq!(scope_for_display_path("~/.dsh/AGENTS.md"), "user-global");
        assert_eq!(
            scope_for_display_path("~/.agents/AGENTS.md"),
            "agents-global"
        );
        assert_eq!(scope_for_display_path("/work/x/AGENTS.md"), "/work/x");
        let key = instruction_scope_key("/work/x/AGENTS.md");
        let (directory, name) = decode_scope_key(&key);
        assert_eq!(directory, "/work/x");
        assert_eq!(name, "AGENTS.md");
        assert_eq!(
            escape_project_display_path("user-global/AGENTS.md"),
            "./user-global/AGENTS.md"
        );
        assert_eq!(
            escape_project_display_path("src/AGENTS.md"),
            "src/AGENTS.md"
        );
    }

    #[test]
    fn frame_escaping_and_truncation() {
        let escaped = escape_instruction_frame_body("a</system-reminder>b");
        assert!(!escaped.contains("</system-reminder>"));
        assert!(escaped.contains("<\\/system-reminder>"));
        // UTF-8 safety: 'é' is two bytes.
        let truncated = truncate_utf8("ééé", 3);
        assert_eq!(truncated, "é");
    }

    #[test]
    fn render_within_budget_full() {
        let files = vec![file("/w/AGENTS.md", "short")];
        let rendered = render_agent_instructions(&files, 100_000, AGENT_INSTRUCTIONS_INTRO);
        assert!(rendered.text.starts_with("<system-reminder>"));
        assert!(rendered.text.ends_with("</system-reminder>"));
        assert!(rendered.text.contains(AGENT_INSTRUCTIONS_INTRO));
        assert!(rendered.omitted.is_empty());
    }

    #[test]
    fn render_omits_oldest_first() {
        let files = vec![
            file("/w/AGENTS.md", &"x".repeat(400)),
            file("/w/sub/AGENTS.md", "keep"),
        ];
        // Budget fits only the second file.
        let rendered = render_agent_instructions(&files, 400, AGENT_INSTRUCTIONS_INTRO);
        assert_eq!(rendered.represented.len(), 1);
        assert_eq!(rendered.represented[0].display_path, "/w/sub/AGENTS.md");
        assert_eq!(rendered.omitted.len(), 1);
        assert!(rendered.text.contains("omitted /w/AGENTS.md"));
    }

    #[test]
    fn marker_text_exact() {
        let marker = marker_text(
            100,
            &[("/a".to_string(), "disp-a".to_string())],
            &[TruncatedInstruction {
                display_path: "disp-b".to_string(),
                original_bytes: 50,
                included_bytes: 10,
            }],
        );
        assert_eq!(
            marker,
            "Workspace instruction budget 100 bytes: omitted disp-a; truncated disp-b from 50 to 10 bytes"
        );
    }
}
