//! `/goal` command-input projection and native user-bubble presentation.

use dsh_ui_prelude::{
    ActiveTheme, Locale,
    gpui::{self, App, Div, FontWeight, Hsla, StyledText, TextRun, div, prelude::*, px, relative},
};

use super::{
    copy::message,
    reference::{CommandRange, match_command_reference},
};

pub const GOAL_COMMAND: &str = "goal";
pub const DEFINITION_KIND: &str = "goal-command-input";
pub const VIEW_KIND: &str = "command-input";
pub const TARGET: &str = "chat";

/// Goal-owned human command input projected independently of model messages.
#[derive(Clone, Debug, PartialEq)]
pub struct GoalCommandInputData {
    pub command_id: String,
    pub text: String,
    pub time: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GoalCommandInputState {
    pub command_id: String,
    pub text: String,
    pub time: i64,
    pub seq: u64,
}

/// The typed portion of one durable `command/run` event used by this projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandRun {
    pub command_id: String,
    pub name: String,
    pub args: Option<String>,
    pub seq: u64,
    pub time: i64,
}

/// Derive the visible command line from its structured durable run, removing
/// only trailing parser whitespace.
pub fn goal_command_text(run: &CommandRun) -> String {
    format!(
        "/{}{}",
        run.name,
        run.args.as_deref().unwrap_or_default().trim_end()
    )
}

/// The goal definition matches only a `/goal` run and starts one independent node.
pub fn match_goal_command(event_type: &str, run: &CommandRun) -> Option<String> {
    (event_type == "command/run" && run.name == GOAL_COMMAND).then(|| run.command_id.clone())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartError;

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("goal-command-input start requires command/run")
    }
}

impl std::error::Error for StartError {}

pub fn start_command_input(
    event_type: &str,
    run: &CommandRun,
) -> Result<GoalCommandInputState, StartError> {
    if event_type != "command/run" {
        return Err(StartError);
    }
    Ok(GoalCommandInputState {
        command_id: run.command_id.clone(),
        seq: run.seq,
        time: run.time,
        text: goal_command_text(run),
    })
}

pub fn update_command_input(state: &GoalCommandInputState) -> GoalCommandInputState {
    state.clone()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeLocation {
    Unresolved,
    Session,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GoalCommandViewNode {
    pub key: String,
    pub kind: &'static str,
    pub id: String,
    pub target: &'static str,
    pub anchor_seq: f64,
    pub location: NodeLocation,
    pub visibility: &'static str,
    pub data: GoalCommandInputData,
}

/// Build the chat view node at seq − 0.1 so the human input precedes the
/// generic command result row derived from the same run.
pub fn build_view_node(
    key: &str,
    id: &str,
    state: Option<&GoalCommandInputState>,
    start_location: Option<NodeLocation>,
) -> Option<GoalCommandViewNode> {
    let state = state?;
    Some(GoalCommandViewNode {
        key: key.to_owned(),
        kind: VIEW_KIND,
        id: id.to_owned(),
        target: TARGET,
        anchor_seq: state.seq as f64 - 0.1,
        location: start_location.unwrap_or(NodeLocation::Unresolved),
        visibility: "visible",
        data: GoalCommandInputData {
            command_id: state.command_id.clone(),
            text: state.text.clone(),
            time: state.time,
        },
    })
}

fn run(len: usize, family: &str, weight: FontWeight, color: Hsla) -> TextRun {
    let mut font = gpui::font(family.to_owned());
    font.weight = weight;
    TextRun {
        len,
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// Text runs for the echoed line. Only the confirmed leading `/goal` range is
/// code-styled; repeated `/goal` spelling in the objective remains body text.
pub fn command_text_runs(text: &str, cx: &App) -> Vec<TextRun> {
    let theme = cx.theme();
    let palette = &theme.palette;
    let body = || {
        run(
            text.len(),
            &theme.typography.text_family,
            FontWeight::NORMAL,
            palette.alias_label_primary.into(),
        )
    };
    let facts = [CommandRange {
        start: 0,
        end: GOAL_COMMAND.len() + 1,
        name: GOAL_COMMAND,
    }];
    let Some(command) = match_command_reference(text, 0, Some(&facts)) else {
        return vec![body()];
    };
    // The confirmed token is the fixed ASCII `/goal`; its UTF-16 length and byte
    // length are therefore identical. The match oracle still validates its facts.
    let split = command.range.end - command.range.start;
    if split == 0 || split >= text.len() {
        return vec![run(
            text.len(),
            &theme.typography.code_family,
            FontWeight::MEDIUM,
            palette.alias_state_business_primary.into(),
        )];
    }
    vec![
        run(
            split,
            &theme.typography.code_family,
            FontWeight::MEDIUM,
            palette.alias_state_business_primary.into(),
        ),
        run(
            text.len() - split,
            &theme.typography.text_family,
            FontWeight::NORMAL,
            palette.alias_label_primary.into(),
        ),
    ]
}

/// Right-aligned `/goal` input bubble without ordinary message actions. The
/// group label remains locale-owned even though GPUI accessibility metadata is
/// supplied by the host adapter outside this unit.
pub fn goal_command_input_view(text: &str, locale: Locale, cx: &App) -> Div {
    let theme = cx.theme();
    let palette = &theme.palette;
    let font_size = theme.typography.content_font_size;
    let line_height = 22.0 + theme.typography.delta();
    let runs = command_text_runs(text, cx);
    let _group_label = message(locale, "commandInput.aria");
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .flex_col()
                .items_end()
                .min_w_0()
                .max_w(relative(0.702))
                .child(
                    div()
                        .max_w_full()
                        .px(px(16.))
                        .py(px(10.))
                        .rounded(px(20.))
                        .bg(palette.specific_bubble)
                        .text_color(palette.alias_label_primary)
                        .text_size(px(font_size))
                        .line_height(px(line_height))
                        .whitespace_normal()
                        .child(StyledText::new(text.to_owned()).with_runs(runs)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(seq: u64, args: Option<&str>) -> CommandRun {
        CommandRun {
            command_id: "command-goal".into(),
            name: "goal".into(),
            args: args.map(str::to_owned),
            seq,
            time: 1_700_000_000_000 + seq as i64,
        }
    }

    #[test]
    fn projection_matches_goal_and_preserves_internal_multiline_arguments() {
        let goal = run(2, Some("\nfirst line\nsecond line \n"));
        assert_eq!(
            match_goal_command("command/run", &goal).as_deref(),
            Some("command-goal")
        );
        assert_eq!(goal_command_text(&goal), "/goal\nfirst line\nsecond line");
        let plan = CommandRun {
            name: "plan".into(),
            args: Some(String::new()),
            ..run(1, None)
        };
        assert_eq!(match_goal_command("command/run", &plan), None);
    }

    #[test]
    fn start_and_build_follow_the_view_node_contract() {
        let goal = run(3, None);
        let state = start_command_input("command/run", &goal).unwrap();
        assert_eq!(state.text, "/goal");
        assert_eq!(update_command_input(&state), state);
        assert_eq!(build_view_node("key", "id", None, None), None);
        assert_eq!(
            build_view_node("key", "id", Some(&state), None).unwrap(),
            GoalCommandViewNode {
                key: "key".into(),
                kind: "command-input",
                id: "id".into(),
                target: "chat",
                anchor_seq: 2.9,
                location: NodeLocation::Unresolved,
                visibility: "visible",
                data: GoalCommandInputData {
                    command_id: "command-goal".into(),
                    text: "/goal".into(),
                    time: state.time,
                },
            }
        );
        assert!(start_command_input("command/done", &goal).is_err());
    }
}
