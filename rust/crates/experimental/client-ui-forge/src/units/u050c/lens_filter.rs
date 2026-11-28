//! A changes view's filter lens: the request to the host, its progress and
//! result, and which hunks it folds. The React oracle drives the host stream
//! through effect timing; this port keeps the exact run-state transitions in a
//! platform-neutral reducer the native shell drives.

use std::collections::{HashMap, HashSet};

use crate::units::u044::types::{
    ForgeDiffHunk, ForgeLensKeep, ForgeLensRequestSource, ForgeLineRange, ForgeRegisteredLens,
};

/// Where a lens request stands for the shown files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LensRun {
    /// No lens is chosen, or the files have not loaded.
    Idle,
    /// The lens runs; `done` and `total` are None before it reports progress.
    Running {
        done: Option<u64>,
        total: Option<u64>,
    },
    /// The files the lens keeps, by path.
    Ready {
        files: HashMap<String, ForgeLensKeep>,
    },
    /// The request failed with a remote error code and message, or with
    /// `forgePanel/lens-interrupted` and no message when the stream ended
    /// without a result, as after a lost connection.
    Failed { code: String, message: String },
}

/// Names one lens at one registered version, so a lens registered again at
/// another version is asked again.
pub fn lens_key_of(lens: &ForgeRegisteredLens) -> String {
    format!("{}\u{0}{}", lens.id, lens.version)
}

/// Scope key of the shown source at one version of its files: equal files of
/// another scope have other old sides, so results never carry over.
pub fn scope_key_of(source: &ForgeLensRequestSource, version: &str) -> String {
    format!(
        "{}\u{0}{version}",
        serde_json::to_string(source).expect("lens source serializes")
    )
}

/// Key of one run: the scope, the lens at its version, and the attempt.
pub fn run_key_of(scope: &str, lens_key: &str, attempt: u64) -> String {
    format!("{scope}\u{0}{lens_key}\u{0}{attempt}")
}

/// The files each lens keeps, by lens identity and version, for one scope.
#[derive(Clone, Debug, Default)]
pub struct LensResults {
    pub scope: Option<String>,
    pub files: HashMap<String, HashMap<String, ForgeLensKeep>>,
}

impl LensResults {
    /// Results of the scope, empty while the shown scope differs.
    pub fn for_scope<'a>(
        &'a self,
        scope: &str,
    ) -> Option<&'a HashMap<String, HashMap<String, ForgeLensKeep>>> {
        (self.scope.as_deref() == Some(scope)).then_some(&self.files)
    }

    /// Keep the result of one lens, dropping results of any other scope.
    pub fn insert(&mut self, scope: &str, lens_key: &str, files: HashMap<String, ForgeLensKeep>) {
        if self.scope.as_deref() != Some(scope) {
            self.scope = Some(scope.to_string());
            self.files.clear();
        }
        self.files.insert(lens_key.to_string(), files);
    }

    /// Read what a registered lens keeps of the shown files.
    pub fn result_of(&self, lens: &ForgeRegisteredLens) -> Option<&HashMap<String, ForgeLensKeep>> {
        self.files.get(&lens_key_of(lens))
    }
}

/// Reducer of one view's lens runs, keyed as the oracle keys them.
#[derive(Clone, Debug, Default)]
pub struct LensRunTracker {
    run: Option<(String, LensRun)>,
}

impl LensRunTracker {
    /// The run started for `key`.
    pub fn begin(&mut self, key: &str) {
        self.run = Some((
            key.to_string(),
            LensRun::Running {
                done: None,
                total: None,
            },
        ));
    }

    /// A progress frame of the run.
    pub fn progress(&mut self, key: &str, done: u64, total: u64) {
        if self.run.as_ref().is_some_and(|(k, _)| k == key) {
            self.run = Some((
                key.to_string(),
                LensRun::Running {
                    done: Some(done),
                    total: Some(total),
                },
            ));
        }
    }

    /// The stream ended without a result, as after a lost connection.
    pub fn interrupted(&mut self, key: &str) {
        if self.run.as_ref().is_some_and(|(k, _)| k == key) {
            self.run = Some((
                key.to_string(),
                LensRun::Failed {
                    code: "forgePanel/lens-interrupted".into(),
                    message: String::new(),
                },
            ));
        }
    }

    /// The request failed; a remote error keeps its code, others use
    /// `forgePanel/lens-failed`.
    pub fn fail(&mut self, key: &str, code: Option<String>, message: String) {
        if self.run.as_ref().is_some_and(|(k, _)| k == key) {
            self.run = Some((
                key.to_string(),
                LensRun::Failed {
                    code: code.unwrap_or_else(|| "forgePanel/lens-failed".into()),
                    message,
                },
            ));
        }
    }

    /// The run the view shows: idle without a key, ready once the lens answered
    /// for this scope and files, the tracker's run while it is the current key.
    pub fn shown(
        &self,
        key: Option<&str>,
        known: Option<HashMap<String, ForgeLensKeep>>,
    ) -> LensRun {
        let Some(key) = key else { return LensRun::Idle };
        if let Some(files) = known {
            return LensRun::Ready { files };
        }
        match &self.run {
            Some((k, run)) if k == key => run.clone(),
            _ => LensRun::Idle,
        }
    }
}

/// Whether a hunk's lines on one side meet any of the ranges.
fn meets(start: u32, count: u32, ranges: &[ForgeLineRange]) -> bool {
    count > 0 && {
        let end = start + count - 1;
        ranges
            .iter()
            .any(|range| range.start <= end && range.end >= start)
    }
}

/// The hunks of a kept file that touch none of the lens's lines on either side.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn hunk(old_start: u32, old_lines: u32, new_start: u32, new_lines: u32) -> ForgeDiffHunk {
        ForgeDiffHunk {
            old_start,
            old_lines,
            new_start,
            new_lines,
            lines: vec![],
        }
    }

    fn range(start: u32, end: u32) -> ForgeLineRange {
        ForgeLineRange { start, end }
    }

    #[test]
    fn folds_hunks_touching_no_kept_line() {
        let hunks = vec![hunk(1, 3, 1, 3), hunk(10, 3, 10, 3), hunk(20, 3, 20, 3)];
        let keep = ForgeLensKeep {
            ranges: Some(crate::units::u044::types::ForgeLensRanges {
                old: vec![range(10, 10)],
                new: vec![],
            }),
        };
        let folded = folded_hunks(&hunks, &keep);
        assert!(folded.contains(&0) && folded.contains(&2) && !folded.contains(&1));
        let empty = folded_hunks(&hunks, &ForgeLensKeep::default());
        assert!(empty.is_empty());
    }

    #[test]
    fn zero_count_side_meets_nothing() {
        let hunks = vec![hunk(5, 0, 5, 2)];
        let keep = ForgeLensKeep {
            ranges: Some(crate::units::u044::types::ForgeLensRanges {
                old: vec![range(1, 100)],
                new: vec![],
            }),
        };
        // The old side of an insertion holds no lines, so only the new side decides.
        assert!(folded_hunks(&hunks, &keep).contains(&0));
    }

    #[test]
    fn keys_nul_separate_parts() {
        let lens = ForgeRegisteredLens {
            id: "a".into(),
            version: "1".into(),
        };
        assert_eq!(lens_key_of(&lens), "a\u{0}1");
        assert_eq!(run_key_of("s", "l", 3), "s\u{0}l\u{0}3");
    }

    #[test]
    fn tracker_progress_ready_and_interrupted() {
        let mut tracker = LensRunTracker::default();
        assert_eq!(tracker.shown(Some("k"), None), LensRun::Idle);
        tracker.begin("k");
        assert_eq!(
            tracker.shown(Some("k"), None),
            LensRun::Running {
                done: None,
                total: None
            }
        );
        tracker.progress("k", 1, 2);
        assert_eq!(
            tracker.shown(Some("k"), None),
            LensRun::Running {
                done: Some(1),
                total: Some(2)
            }
        );
        let files = HashMap::new();
        assert!(matches!(
            tracker.shown(Some("k"), Some(files)),
            LensRun::Ready { .. }
        ));
        tracker.interrupted("k");
        assert_eq!(
            tracker.shown(Some("k"), None),
            LensRun::Failed {
                code: "forgePanel/lens-interrupted".into(),
                message: String::new()
            }
        );
        // A stale key never shows the new run.
        assert_eq!(tracker.shown(Some("other"), None), LensRun::Idle);
    }

    #[test]
    fn results_hold_one_scope() {
        let mut results = LensResults::default();
        results.insert("s1", "lens", HashMap::new());
        assert!(results.for_scope("s1").is_some());
        results.insert("s2", "lens", HashMap::new());
        assert!(results.for_scope("s1").is_none());
        assert!(results.for_scope("s2").is_some());
    }
}
