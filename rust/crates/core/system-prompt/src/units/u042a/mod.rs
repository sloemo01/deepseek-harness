//! System prompt registry, variable interpolation, section admission, and projection.
//!
//! Ported from `packages/core/system-prompt/src/{index,admission,projection}.ts`.

use std::collections::{BTreeMap, HashMap, HashSet};

use dsh_prelude::serde::{Deserialize, Serialize};

pub mod registry;
pub mod render;

pub use registry::{
    AssembleContext, ContributionText, PromptContext, PromptSection, RegistrationDisposer,
    SectionRegistration, SystemPrompt, VariableProvider,
};
pub use render::{
    AssembledContext, AssembledSection, ContextSnapshotSection, PERSONA_PREFIX_SECTION,
    PERSONA_SUFFIX_SECTION, PromptAssembly, TOOL_ORDER_REST, context_order,
    interpolate_prompt_text, join_context_sections, render_context_sections,
    render_context_snapshot, render_prompt, section_order,
};

/// Projection key and version matching `sectionAdmissionsDefinition`.
pub const SECTION_ADMISSIONS_PROJECTION_KEY: &str = "systemSections";
pub const SECTION_ADMISSIONS_STATE_VERSION: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemPromptError {
    EmptySectionName,
    DuplicateSection(String),
    MultipleCompleteSections(Vec<String>),
    DuplicateContext(String),
    BlankRetirement(String),
    InvalidVariableName(String),
    DuplicateVariableInScope { name: String, scoped: bool },
    DuplicateContextInScope { name: String, scoped: bool },
    EffectRegistration(String),
    ProviderFailed(String),
}

impl std::fmt::Display for SystemPromptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptySectionName => write!(f, "assembled prompt section name must be nonempty"),
            Self::DuplicateSection(name) => {
                write!(f, "duplicate assembled prompt section \"{name}\"")
            }
            Self::MultipleCompleteSections(names) => {
                write!(
                    f,
                    "more than one complete system prompt section is active: {names:?}"
                )
            }
            Self::DuplicateContext(name) => {
                write!(f, "duplicate dynamic prompt context \"{name}\"")
            }
            Self::BlankRetirement(name) => {
                write!(
                    f,
                    "retirement for prompt section \"{name}\" requires nonempty literal text"
                )
            }
            Self::InvalidVariableName(name) => {
                write!(
                    f,
                    "invalid prompt variable name \"{name}\" (must match /^[a-z][a-z0-9_]*$/)"
                )
            }
            Self::DuplicateVariableInScope { name, scoped } => {
                if *scoped {
                    write!(
                        f,
                        "prompt variable \"{name}\" is already registered in this scope"
                    )
                } else {
                    write!(
                        f,
                        "prompt variable \"{name}\" is already registered (for a per-agent value, register through that agent's scope instead)"
                    )
                }
            }
            Self::DuplicateContextInScope { name, scoped } => {
                if *scoped {
                    write!(
                        f,
                        "prompt context \"{name}\" is already registered in this scope"
                    )
                } else {
                    write!(
                        f,
                        "prompt context \"{name}\" is already registered (for a per-agent override, register through that agent's scope instead)"
                    )
                }
            }
            Self::EffectRegistration(message) => write!(f, "{message}"),
            Self::ProviderFailed(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for SystemPromptError {}

/// Effective instructions contributed by one source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct CommittedSection {
    pub name: String,
    pub order: i64,
    pub text: String,
}

/// Committed system instructions recovered from the Session log.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SectionAdmissions {
    pub sections: Vec<CommittedSection>,
    pub complete: bool,
    pub needs_rebuild: bool,
}

/// Per-section state attached to a durable `system/message` source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "state", rename_all = "kebab-case")]
pub enum SystemPromptSectionState {
    Active {
        name: String,
        order: i64,
        #[serde(rename = "contentIndex")]
        content_index: usize,
        #[serde(
            default,
            rename = "noticeIndex",
            skip_serializing_if = "Option::is_none"
        )]
        notice_index: Option<Vec<usize>>,
    },
    Retired {
        name: String,
        #[serde(rename = "noticeIndex")]
        notice_index: Vec<usize>,
    },
}

/// Structured system message produced by admission/rebuild.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SystemMessageDraft {
    pub content: Vec<String>,
    pub sections: Vec<SystemPromptSectionState>,
    pub complete: bool,
    pub reset: bool,
}

/// Captured instruction text, distinct from a source's retirement notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderedSection {
    Active {
        name: String,
        order: i64,
        text: String,
        replacement: Option<String>,
        complete: bool,
    },
    Retired {
        name: String,
        order: i64,
        notice: String,
        complete: bool,
    },
}

impl RenderedSection {
    pub fn name(&self) -> &str {
        match self {
            Self::Active { name, .. } | Self::Retired { name, .. } => name,
        }
    }

    pub fn order(&self) -> i64 {
        match self {
            Self::Active { order, .. } | Self::Retired { order, .. } => *order,
        }
    }

    pub fn is_complete(&self) -> bool {
        match self {
            Self::Active { complete, .. } | Self::Retired { complete, .. } => *complete,
        }
    }
}

/// Operation that brings committed state to the captured contributions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemAdmission {
    Append(Vec<SystemMessageDraft>),
    Rebuild(SystemMessageDraft),
}

fn supersession_notice(complete: bool, has_instructions: bool) -> &'static str {
    if !has_instructions {
        "From this point onward, none of the earlier system-prompt sections apply."
    } else if complete {
        "From this point onward, the following complete system prompt replaces all earlier system-prompt sections."
    } else {
        "From this point onward, the following system-prompt sections replace all earlier system-prompt sections."
    }
}

/// Reject contributions that cannot be attributed to one named source.
pub fn assert_distinct_sections(sections: &[RenderedSection]) -> Result<(), SystemPromptError> {
    let mut seen = HashSet::new();
    let mut complete_names = Vec::new();
    for section in sections {
        let name = section.name();
        if name.is_empty() {
            return Err(SystemPromptError::EmptySectionName);
        }
        if !seen.insert(name) {
            return Err(SystemPromptError::DuplicateSection(name.to_owned()));
        }
        if section.is_complete() {
            complete_names.push(name.to_owned());
        }
    }
    if complete_names.len() > 1 {
        return Err(SystemPromptError::MultipleCompleteSections(complete_names));
    }
    Ok(())
}

/// Interpolate `{{variable}}` placeholders using the supplied variable map.
pub fn interpolate_variables(template: &str, vars: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("}}") {
            let key = after[..end].trim();
            if let Some(val) = vars.get(key) {
                out.push_str(val);
            } else {
                out.push_str("{{");
                out.push_str(&after[..end]);
                out.push_str("}}");
            }
            rest = &after[end + 2..];
        } else {
            out.push_str("{{");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Sort assembled sections in ascending `order`, breaking ties by code-unit name order.
pub fn sort_sections_keyed(sections: &mut [render::AssembledSection]) {
    sections.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.name.cmp(&b.name)));
}

/// Sort sections in ascending `order`, breaking ties by code-unit (lexicographic) `name` order.
pub fn sort_sections(sections: &mut [RenderedSection]) {
    sections.sort_by(|a, b| {
        a.order()
            .cmp(&b.order())
            .then_with(|| a.name().cmp(b.name()))
    });
}

fn push_text(content: &mut Vec<String>, text: &str) -> usize {
    let idx = content.len();
    content.push(text.trim().to_owned());
    idx
}

fn build_draft(
    sections: &[RenderedSection],
    complete: bool,
    reset: bool,
    leading_notice: Option<&str>,
) -> SystemMessageDraft {
    let mut content = Vec::new();
    let mut states = Vec::new();
    if let Some(notice) = leading_notice {
        push_text(&mut content, notice);
    }
    for section in sections {
        match section {
            RenderedSection::Active {
                name,
                order,
                text,
                replacement,
                ..
            } => {
                let trimmed = text.trim();
                if trimmed.is_empty() && !complete {
                    continue;
                }
                let notice_index = replacement
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|notice| vec![push_text(&mut content, notice)]);
                let content_index = push_text(&mut content, trimmed);
                states.push(SystemPromptSectionState::Active {
                    name: name.clone(),
                    order: *order,
                    content_index,
                    notice_index,
                });
            }
            RenderedSection::Retired { name, notice, .. } => {
                let idx = push_text(&mut content, notice);
                states.push(SystemPromptSectionState::Retired {
                    name: name.clone(),
                    notice_index: vec![idx],
                });
            }
        }
    }
    SystemMessageDraft {
        content,
        sections: states,
        complete,
        reset,
    }
}

/// Compare captured source values with committed state to produce append deltas or a rebuild.
pub fn assemble_system_admission(
    state: &SectionAdmissions,
    sections: &[RenderedSection],
) -> Result<SystemAdmission, SystemPromptError> {
    assert_distinct_sections(sections)?;
    let previous: HashMap<&str, &CommittedSection> = state
        .sections
        .iter()
        .map(|s| (s.name.as_str(), s))
        .collect();
    let eligible: Vec<RenderedSection> = sections
        .iter()
        .filter(|s| {
            !matches!(s, RenderedSection::Retired { .. }) || previous.contains_key(s.name())
        })
        .cloned()
        .collect();

    let complete = sections.iter().any(RenderedSection::is_complete);
    if state.needs_rebuild {
        let active: Vec<RenderedSection> = eligible
            .into_iter()
            .filter(
                |s| matches!(s, RenderedSection::Active { text, .. } if !text.trim().is_empty()),
            )
            .collect();
        return Ok(SystemAdmission::Rebuild(build_draft(
            &active, complete, true, None,
        )));
    }

    if complete != state.complete {
        let has_instructions = eligible
            .iter()
            .any(|s| matches!(s, RenderedSection::Active { text, .. } if !text.trim().is_empty()));
        let notice = supersession_notice(complete, has_instructions);
        return Ok(SystemAdmission::Append(vec![build_draft(
            &eligible,
            complete,
            true,
            Some(notice),
        )]));
    }

    let mut updates = Vec::new();
    for section in &eligible {
        match section {
            RenderedSection::Retired { .. } => updates.push(section.clone()),
            RenderedSection::Active {
                name, order, text, ..
            } => {
                let trimmed = text.trim();
                match previous.get(name.as_str()) {
                    None => {
                        if complete || !trimmed.is_empty() {
                            updates.push(section.clone());
                        }
                    }
                    Some(committed) => {
                        if committed.text != trimmed || committed.order != *order {
                            updates.push(section.clone());
                        }
                    }
                }
            }
        }
    }

    if updates.is_empty() {
        return Ok(SystemAdmission::Append(Vec::new()));
    }

    if complete {
        let has_instructions = updates
            .iter()
            .any(|s| matches!(s, RenderedSection::Active { text, .. } if !text.trim().is_empty()));
        let notice = supersession_notice(true, has_instructions);
        return Ok(SystemAdmission::Append(vec![build_draft(
            &updates,
            true,
            true,
            Some(notice),
        )]));
    }

    Ok(SystemAdmission::Append(vec![build_draft(
        &updates, false, false, None,
    )]))
}

/// Fold a `compaction/summary` or `system/message` event into `SectionAdmissions`.
pub fn fold_section_admissions(
    state: &SectionAdmissions,
    event_type: &str,
    draft: Option<&SystemMessageDraft>,
) -> SectionAdmissions {
    if event_type == "compaction/summary" {
        if state.needs_rebuild {
            return state.clone();
        }
        return SectionAdmissions {
            sections: state.sections.clone(),
            complete: state.complete,
            needs_rebuild: true,
        };
    }
    if event_type != "system/message" {
        return state.clone();
    }
    let Some(msg) = draft else {
        return SectionAdmissions {
            sections: Vec::new(),
            complete: false,
            needs_rebuild: true,
        };
    };
    if !msg.reset && msg.sections.is_empty() {
        return state.clone();
    }
    let mut map: BTreeMap<String, CommittedSection> = if msg.reset {
        BTreeMap::new()
    } else {
        state
            .sections
            .iter()
            .map(|s| (s.name.clone(), s.clone()))
            .collect()
    };
    for sec in &msg.sections {
        match sec {
            SystemPromptSectionState::Retired { name, .. } => {
                map.remove(name);
            }
            SystemPromptSectionState::Active {
                name,
                order,
                content_index,
                ..
            } => {
                if let Some(text) = msg.content.get(*content_index) {
                    map.insert(
                        name.clone(),
                        CommittedSection {
                            name: name.clone(),
                            order: *order,
                            text: text.clone(),
                        },
                    );
                }
            }
        }
    }
    SectionAdmissions {
        sections: map.into_values().collect(),
        complete: msg.complete,
        needs_rebuild: if msg.reset {
            false
        } else {
            state.needs_rebuild
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_append_noop_and_compaction_rebuild() {
        let s0 = SectionAdmissions::default();
        let sections = vec![RenderedSection::Active {
            name: "base".into(),
            order: 10,
            text: "  Hello {{user}}  ".into(),
            replacement: None,
            complete: false,
        }];
        let mut vars = HashMap::new();
        vars.insert("user".into(), "Nehal".into());
        let interpolated = vec![RenderedSection::Active {
            name: "base".into(),
            order: 10,
            text: interpolate_variables("  Hello {{user}}  ", &vars),
            replacement: None,
            complete: false,
        }];

        let adm = assemble_system_admission(&s0, &interpolated).unwrap();
        let SystemAdmission::Append(msgs) = adm else {
            panic!("expected append");
        };
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].content, vec!["Hello Nehal"]);

        let s1 = fold_section_admissions(&s0, "system/message", Some(&msgs[0]));
        assert_eq!(s1.sections.len(), 1);
        assert!(!s1.needs_rebuild);

        // Identical assembly emits nothing.
        let adm2 = assemble_system_admission(&s1, &interpolated).unwrap();
        assert_eq!(adm2, SystemAdmission::Append(Vec::new()));

        // Compaction marks needs_rebuild, next admission returns Rebuild.
        let s2 = fold_section_admissions(&s1, "compaction/summary", None);
        assert!(s2.needs_rebuild);
        let adm3 = assemble_system_admission(&s2, &sections).unwrap();
        let SystemAdmission::Rebuild(rebuilt) = adm3 else {
            panic!("expected rebuild");
        };
        assert!(rebuilt.reset);
        let s3 = fold_section_admissions(&s2, "system/message", Some(&rebuilt));
        assert!(!s3.needs_rebuild);
    }
}
