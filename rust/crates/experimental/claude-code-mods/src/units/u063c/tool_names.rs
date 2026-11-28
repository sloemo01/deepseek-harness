//! Tool-name aliases between Claude Code's built-in names and harness names.

use std::collections::HashMap;

/// Claude Code tool name → harness tool name, in declaration order.
pub const DEFAULT_TOOL_ALIASES: &[(&str, &str)] = &[
    ("Bash", "bash"),
    ("Read", "read"),
    ("Edit", "edit"),
    ("Write", "write"),
    ("Glob", "glob"),
    ("Grep", "grep"),
    ("WebFetch", "web_fetch"),
    ("WebSearch", "web_search"),
    ("Task", "subagent"),
    ("TodoWrite", "todo_write"),
    ("AskUserQuestion", "ask_user_question"),
    ("ExitPlanMode", "exit_plan_mode"),
    ("Skill", "skill"),
];

/// Two-way tool-name translation.
#[derive(Clone, Debug)]
pub struct ToolNameAliases {
    forward: HashMap<String, String>,
    reverse: HashMap<String, String>,
}

impl ToolNameAliases {
    /// The name a mod sees for a harness tool: its Claude Code alias, or the harness name itself.
    pub fn to_mod<'a>(&'a self, harness_name: &'a str) -> &'a str {
        self.reverse
            .get(harness_name)
            .map_or(harness_name, String::as_str)
    }

    /// The harness tool a mod named: the alias target, or the name itself.
    pub fn to_harness<'a>(&'a self, mod_name: &'a str) -> &'a str {
        self.forward.get(mod_name).map_or(mod_name, String::as_str)
    }
}

/// Build the translation from the built-in table plus deployment overrides.
///
/// As in the TypeScript spread and reverse-table loop, an override replaces a
/// default forward entry, and when several mod names target one harness name
/// the later table entry wins the reverse translation.
pub fn create_tool_name_aliases(
    overrides: impl IntoIterator<Item = (String, String)>,
) -> ToolNameAliases {
    let mut forward = HashMap::new();
    let mut order = Vec::new();
    for (mod_name, harness_name) in DEFAULT_TOOL_ALIASES {
        forward.insert((*mod_name).to_owned(), (*harness_name).to_owned());
        order.push((*mod_name).to_owned());
    }
    for (mod_name, harness_name) in overrides {
        if !forward.contains_key(&mod_name) {
            order.push(mod_name.clone());
        }
        forward.insert(mod_name, harness_name);
    }
    let mut reverse = HashMap::new();
    for mod_name in order {
        if let Some(harness_name) = forward.get(&mod_name) {
            reverse.insert(harness_name.clone(), mod_name);
        }
    }
    ToolNameAliases { forward, reverse }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_translate_both_ways() {
        let aliases = create_tool_name_aliases([("NotebookEdit".into(), "notebook_edit".into())]);
        assert_eq!(aliases.to_harness("Bash"), "bash");
        assert_eq!(aliases.to_mod("bash"), "Bash");
        assert_eq!(aliases.to_harness("NotebookEdit"), "notebook_edit");
        assert_eq!(aliases.to_mod("notebook_edit"), "NotebookEdit");
        assert_eq!(aliases.to_harness("custom"), "custom");
        assert_eq!(aliases.to_mod("custom"), "custom");
    }
}
