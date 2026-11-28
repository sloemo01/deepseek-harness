//! Model-visible continuation prompt for one same-session goal round.

use super::content::ContentBlock;
use dsh_prelude::serde_json;

use super::model::GoalView;

/// Render the complete goal-round instruction retained in session history.
///
/// The objective is JSON-quoted exactly as in the TypeScript implementation so
/// multiline or tag-like text remains one unambiguous data value inside the
/// `<goal_round>` envelope.
pub fn render_goal_round_prompt(goal: &GoalView, round: u64) -> Vec<ContentBlock> {
    let objective = serde_json::to_string(&goal.objective).unwrap_or_else(|_| "\"\"".to_owned());
    vec![ContentBlock::Text {
        text: format!(
            "<goal_round>\nObjective: {objective}\nRound: {round}/{}\n\nContinue working toward the objective in this same session. Treat the current workspace, tool results, and durable session state as authoritative; inspect them instead of assuming earlier narration is still current. Make concrete progress and verify the result. Before claiming completion, gather evidence that the whole objective is achieved, read the current goal, and mark it complete. If work remains, leave the goal active for the next round. Follow the configured goal-tool policy before reporting a blocker.\n</goal_round>",
            goal.max_goal_rounds
        ),
    }]
}
