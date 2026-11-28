mod apply;
mod parse;

pub use apply::{HunkFailure, HunkStage, apply_hunks};
pub use parse::{PatchParseError, parse_patch};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub line_number: usize,
    pub context: Option<String>,
    pub old_lines: Vec<String>,
    pub new_lines: Vec<String>,
    pub eof: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    pub line_number: usize,
    pub path: String,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Add(String),
    Delete,
    Update {
        move_to: Option<String>,
        hunks: Vec<Hunk>,
    },
}
