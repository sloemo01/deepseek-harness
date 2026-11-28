//! `/goal` command parser (`set`, `status`, `cancel`).
//!
//! Ported from `packages/goal/command-goal/src/index.ts`.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalCommand {
    Status,
    Cancel,
    Set { objective: String },
}

pub fn parse_goal_command(raw: &str) -> Option<GoalCommand> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("/goal")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let arg = rest.trim();
    if arg.is_empty() || arg.eq_ignore_ascii_case("status") {
        Some(GoalCommand::Status)
    } else if arg.eq_ignore_ascii_case("cancel") || arg.eq_ignore_ascii_case("clear") {
        Some(GoalCommand::Cancel)
    } else {
        Some(GoalCommand::Set {
            objective: arg.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_goal_subcommands() {
        assert_eq!(parse_goal_command("/goal"), Some(GoalCommand::Status));
        assert_eq!(
            parse_goal_command("/goal cancel"),
            Some(GoalCommand::Cancel)
        );
        assert_eq!(
            parse_goal_command("/goal Finish migration"),
            Some(GoalCommand::Set {
                objective: "Finish migration".into()
            })
        );
    }
}
