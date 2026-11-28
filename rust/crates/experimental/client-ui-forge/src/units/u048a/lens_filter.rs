//! Filter-lens run state and the hunk folding decision.

use std::collections::{HashMap, HashSet};

use crate::units::u044::types::{
    ForgeDiffHunk, ForgeLensKeep, ForgeLineRange, ForgeRegisteredLens,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LensRun {
    Idle,
    Running {
        done: Option<u64>,
        total: Option<u64>,
    },
    Ready {
        files: HashMap<String, ForgeLensKeep>,
    },
    Failed {
        code: String,
        message: String,
    },
}

#[derive(Clone, Debug, Default)]
pub struct LensResults {
    pub scope: Option<String>,
    pub files: HashMap<String, HashMap<String, ForgeLensKeep>>,
}

impl LensResults {
    pub fn clear_for_scope(&mut self, scope: &str) {
        if self.scope.as_deref() != Some(scope) {
            self.scope = Some(scope.to_string());
            self.files.clear();
        }
    }
    pub fn insert(
        &mut self,
        scope: &str,
        lens: &ForgeRegisteredLens,
        files: HashMap<String, ForgeLensKeep>,
    ) {
        self.clear_for_scope(scope);
        self.files.insert(lens_key_of(lens), files);
    }
    pub fn result_of(&self, lens: &ForgeRegisteredLens) -> Option<&HashMap<String, ForgeLensKeep>> {
        self.files.get(&lens_key_of(lens))
    }
}

/// Names one lens at one registered version.
pub fn lens_key_of(lens: &ForgeRegisteredLens) -> String {
    format!("{}\0{}", lens.id, lens.version)
}

fn meets(start: u32, count: u32, ranges: &[ForgeLineRange]) -> bool {
    let end = start + count - 1;
    count > 0
        && ranges
            .iter()
            .any(|range| range.start <= end && range.end >= start)
}

/// Indexes of hunks touching none of the lens's lines on either side.
pub fn folded_hunks(hunks: &[ForgeDiffHunk], keep: &ForgeLensKeep) -> HashSet<usize> {
    let Some(ranges) = &keep.ranges else {
        return HashSet::new();
    };
    let mut folded = HashSet::new();
    for (index, hunk) in hunks.iter().enumerate() {
        if !meets(hunk.old_start, hunk.old_lines, &ranges.old)
            && !meets(hunk.new_start, hunk.new_lines, &ranges.new)
        {
            folded.insert(index);
        }
    }
    folded
}
