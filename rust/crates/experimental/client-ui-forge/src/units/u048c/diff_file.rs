//! Platform-neutral logic of one file of the changes view, exactly as
//! `DiffFile.tsx` derives it: counts, the sign column, segment preparation,
//! annotation grouping and placement, line-number width, and the comment
//! range model.

use std::collections::{HashMap, HashSet};

use crate::units::u044::types::{DiffSide, ForgeDiffFile, ForgeDiffStatus};
use crate::units::u048a::annotations::{AnnotationPlace, SourcedAnnotation};
use crate::units::u048a::diff_rows::{
    DiffRow, DiffSegment, EXPAND_STEP, GapReveal, SplitRow, segments_of,
};
use crate::units::u048a::highlight_context::{SideRun, run_key, side_run};

use crate::units::u048b::card::{grouped, t};

/// The sign of one unified row.
pub fn sign_of(row: &DiffRow) -> &'static str {
    match row {
        DiffRow::Add { .. } => "+",
        DiffRow::Del { .. } => "-",
        DiffRow::Context { .. } => "",
    }
}

/// Added and deleted line counts, or the binary label for binary content.
pub fn counts(file: &ForgeDiffFile, locale: &str) -> CountsLabel {
    if file.binary {
        return CountsLabel::Binary(t(locale, "diff.binaryLabel", &[]));
    }
    CountsLabel::Lines {
        added: format!("+{}", grouped(file.additions)),
        deleted: format!("−{}", grouped(file.deletions)),
    }
}

pub enum CountsLabel {
    Binary(String),
    Lines { added: String, deleted: String },
}

/// Whether two comments cover the same lines of the same side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommentRange {
    pub side: DiffSide,
    pub start_line: u32,
    pub end_line: u32,
}

pub fn same_range(a: &CommentRange, b: &CommentRange) -> bool {
    a.side == b.side && a.start_line == b.start_line && a.end_line == b.end_line
}

/// Whether a selection covers one line of a side.
pub fn covers(item: &CommentRange, side: DiffSide, line: u32) -> bool {
    item.side == side && line >= item.start_line && line <= item.end_line
}

/// The editor key of a range, such as `R3-4`.
pub fn range_key(item: &CommentRange) -> String {
    let side = match item.side {
        DiffSide::L => 'L',
        DiffSide::R => 'R',
    };
    format!("{}{}-{}", side, item.start_line, item.end_line)
}

/// A file's annotations as it shows them: on lines, on the whole file, written
/// on an earlier change, and how many the limit leaves out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileAnnotations {
    pub lines: Vec<SourcedAnnotation>,
    pub file: Vec<SourcedAnnotation>,
    pub outdated: Vec<SourcedAnnotation>,
    pub hidden: usize,
}

/// Group the first `limit` annotations of a file by where they show; none
/// show while the limit is unknown.
pub fn group_annotations(
    file: &ForgeDiffFile,
    items: Option<&[SourcedAnnotation]>,
    limit: Option<usize>,
) -> FileAnnotations {
    let mut grouped_out = FileAnnotations::default();
    let (Some(items), Some(limit)) = (items, limit) else {
        return grouped_out;
    };
    if items.is_empty() {
        return grouped_out;
    }
    for item in items.iter().take(limit) {
        let digest = &item.annotation.digest;
        if digest.as_ref().is_some_and(|d| *d != file.digest) {
            grouped_out.outdated.push(item.clone());
        } else if item.annotation.place == AnnotationPlace::File {
            grouped_out.file.push(item.clone());
        } else {
            grouped_out.lines.push(item.clone());
        }
    }
    grouped_out.hidden = items.len().saturating_sub(limit);
    grouped_out
}

/// Whether a line of one side falls in one of the hunks.
pub fn in_hunks(file: &ForgeDiffFile, hunks: &[usize], side: DiffSide, line: u32) -> bool {
    hunks.iter().any(|index| {
        let Some(hunk) = file.hunks.get(*index) else {
            return false;
        };
        let (start, lines) = match side {
            DiffSide::L => (hunk.old_start, hunk.old_lines),
            DiffSide::R => (hunk.new_start, hunk.new_lines),
        };
        line >= start && line < start + lines
    })
}

/// Whether a side-by-side row repeats an unchanged line or shows a change.
pub fn pair_kind(pair: &SplitRow) -> &'static str {
    match &pair.left {
        Some(cell) if cell.kind == "context" => "context",
        _ => "change",
    }
}

/// Whether a file's body draws its hunks line by line rather than a note or a
/// collapsed strip.
pub fn draws_lines(file: &ForgeDiffFile, large: bool, revealed: bool) -> bool {
    !file.binary && !file.oversized && !file.hunks.is_empty() && (!large || revealed)
}

/// Which side a single-sided file shows, if it is single-sided.
pub fn single_side(file: &ForgeDiffFile) -> Option<DiffSide> {
    match file.status {
        ForgeDiffStatus::Added => Some(DiffSide::R),
        ForgeDiffStatus::Deleted => Some(DiffSide::L),
        _ => None,
    }
}

/// Whether the file shows in two columns: split layout with both additions and deletions.
pub fn two_columns(file: &ForgeDiffFile, split: bool) -> bool {
    split && file.additions > 0 && file.deletions > 0
}

/// The widest line number of the file, which sizes the number column.
pub fn maximum_line(file: &ForgeDiffFile, lines: Option<&[String]>) -> u32 {
    let count = lines.map_or(0, |lines| lines.len()) as i64;
    let mut maximum = (count.max(1)).max(count + file.deletions as i64 - file.additions as i64);
    for hunk in &file.hunks {
        maximum = maximum
            .max((hunk.old_start + hunk.old_lines).saturating_sub(1) as i64)
            .max((hunk.new_start + hunk.new_lines).saturating_sub(1) as i64);
    }
    maximum.max(1) as u32
}

/// Width of the number column in `ch` units: at least 2 digits plus padding.
pub fn number_width_ch(maximum: u32) -> u32 {
    maximum.to_string().len().max(2) as u32
}

/// A segment ready to draw: collapsed lines, or rows with the lines each side numbers.
pub enum Prepared {
    Gap {
        index: usize,
        count: Option<u32>,
        edge: crate::units::u048a::diff_rows::GapEdge,
        from: u32,
        to: Option<u32>,
    },
    Folded {
        hunks: Vec<usize>,
    },
    Rows {
        rows: Vec<DiffRow>,
        old_run: Option<SideRun>,
        new_run: Option<SideRun>,
    },
}

/// Prepare the segments of a file for drawing: collapse or fold, and derive
/// the side runs whose lines highlight as one fragment.
pub fn prepare_segments(
    file: &ForgeDiffFile,
    lines: Option<&[String]>,
    open: &HashMap<usize, GapReveal>,
    folded: Option<&HashSet<usize>>,
) -> Vec<Prepared> {
    let empty = HashSet::new();
    let folded = folded.unwrap_or(&empty);
    segments_of(file, lines, open, folded)
        .into_iter()
        .map(|segment| match segment {
            DiffSegment::Rows { rows } => {
                let old_run = side_run(&rows, "old");
                let new_run = side_run(&rows, "new");
                Prepared::Rows {
                    rows,
                    old_run,
                    new_run,
                }
            }
            DiffSegment::Gap {
                index,
                count,
                edge,
                from,
                to,
                ..
            } => Prepared::Gap {
                index,
                count,
                edge,
                from,
                to,
            },
            DiffSegment::Folded { hunks } => Prepared::Folded { hunks },
        })
        .collect()
}

/// The cache key of one side run's highlighted tokens.
pub fn spans_key(change: &str, run: &SideRun) -> String {
    run_key(change, run)
}

/// A hunk that holds an open comment form or a saved comment stays drawn:
/// folding it would move the form, which loses its text.
pub fn foldable_hunks(
    folded: &HashSet<usize>,
    file: &ForgeDiffFile,
    held: &[(DiffSide, u32)],
) -> HashSet<usize> {
    folded
        .iter()
        .copied()
        .filter(|index| {
            !held
                .iter()
                .any(|(side, line)| in_hunks(file, &[*index], *side, *line))
        })
        .collect()
}

/// The label of one gap row.
pub fn gap_label(count: Option<u32>, locale: &str) -> String {
    match count {
        None => t(locale, "diff.unchangedRest", &[]),
        Some(count) => t(
            locale,
            "diff.unchanged",
            &[("count", &grouped(count as u64))],
        ),
    }
}

/// How a gap row draws: one button when the whole gap fits a step, else the
/// step-down/step-up pair around the count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapRowKind {
    /// The whole gap shows on one click; `None` counts the unknown rest.
    Whole,
    /// Step down from the hunk above and step up from the hunk below.
    Steps { down: bool, up: bool },
}

pub fn gap_row_kind(
    count: Option<u32>,
    edge: crate::units::u048a::diff_rows::GapEdge,
) -> GapRowKind {
    use crate::units::u048a::diff_rows::GapEdge;
    if count.is_none() || count.is_some_and(|count| count <= EXPAND_STEP) {
        return GapRowKind::Whole;
    }
    GapRowKind::Steps {
        down: edge != GapEdge::Leading,
        up: edge != GapEdge::Trailing,
    }
}

/// The expansion a whole-gap click performs.
pub fn whole_gap_expansion(count: Option<u32>) -> crate::units::u048a::diff_rows::GapExpansion {
    use crate::units::u048a::diff_rows::GapExpansion;
    if count.is_none() {
        GapExpansion::Down
    } else {
        GapExpansion::All
    }
}

/// The base name of the file's path, as the aria labels name it.
pub fn file_name(path: &str) -> &str {
    match path.rfind('/') {
        Some(index) => &path[index + 1..],
        None => path,
    }
}

/// Hover text of the path: both paths of a renamed file, else the path.
pub fn path_tooltip(file: &ForgeDiffFile) -> String {
    match &file.previous_path {
        Some(previous) if *previous != file.path => format!("{previous} → {}", file.path),
        _ => file.path.clone(),
    }
}

/// Whether a line of one side can start a review selection: it falls in a hunk.
pub fn line_in_any_hunk(file: &ForgeDiffFile, side: DiffSide, line: u32) -> bool {
    file.hunks.iter().any(|hunk| {
        let (start, lines) = match side {
            DiffSide::L => (hunk.old_start, hunk.old_lines),
            DiffSide::R => (hunk.new_start, hunk.new_lines),
        };
        line >= start && line < start + lines
    })
}

/// Which pointer the drag that chooses a review range began on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dragging {
    /// A gutter drag on a line number.
    Gutter,
    /// A drag that began on a row's hover plus, which opens the editor on release.
    Add,
    /// A native text-range drag inside the code.
    Text,
}

/// The line-selection machine of a file's rows, exactly the `choose` /
/// `extendAdd` / `compose` logic of `Lines`: a range across hunks or outside
/// them is refused and keeps the previous selection.
#[derive(Clone, Debug, Default)]
pub struct LineSelection {
    /// The chosen range, if any.
    pub selection: Option<CommentRange>,
    /// Where the current drag began.
    pub origin: Option<(DiffSide, u32)>,
    /// Which drag runs.
    pub dragging: Option<Dragging>,
}

impl LineSelection {
    pub fn new() -> Self {
        Self::default()
    }

    /// Choose a range. Returns whether the range was accepted; a range across
    /// hunks or outside them keeps the previous selection.
    pub fn choose(
        &mut self,
        file: &ForgeDiffFile,
        side: DiffSide,
        line: u32,
        extend: bool,
    ) -> bool {
        let from = if extend && self.origin.is_some_and(|(s, _)| s == side) {
            self.origin.map(|(_, line)| line).unwrap_or(line)
        } else {
            line
        };
        let Some(comment) =
            crate::units::u048a::review::select_review_lines(file, side, from, line)
        else {
            return false;
        };
        if !extend || self.origin.is_none_or(|(s, _)| s != side) {
            self.origin = Some((side, line));
        }
        self.selection = Some(CommentRange {
            side: comment.side,
            start_line: comment.start_line,
            end_line: comment.end_line,
        });
        true
    }

    /// A drag that began on a hover plus extends through every row with a line
    /// on its starting side, wherever the pointer crosses that row.
    pub fn extend_add(
        &mut self,
        file: &ForgeDiffFile,
        buttons: u8,
        old: Option<u32>,
        next: Option<u32>,
    ) -> bool {
        let Some((side, _)) = self.origin else {
            return false;
        };
        if self.dragging != Some(Dragging::Add) || buttons != 1 {
            return false;
        }
        let line = if side == DiffSide::L { old } else { next };
        match line {
            Some(line) => self.choose(file, side, line, true),
            None => false,
        }
    }

    /// Whether a line of one side is inside the chosen range.
    pub fn selected(&self, side: DiffSide, line: Option<u32>) -> bool {
        match (line, &self.selection) {
            (Some(line), Some(selection)) => covers(selection, side, line),
            _ => false,
        }
    }

    /// The end-of-selection plus the hover affordance opens: the selection
    /// whose comment ends on this side's line.
    pub fn plus_at(&self, selecting: bool, side: DiffSide, line: u32) -> bool {
        !selecting
            && self
                .selection
                .as_ref()
                .is_some_and(|selection| selection.side == side && selection.end_line == line)
    }

    /// Clear the selection for the next range, as composing a comment does.
    pub fn compose(&mut self) {
        self.selection = None;
        self.origin = None;
    }

    /// Finish a drag on release or cancel; an `add` release returns the range
    /// the editor opens for.
    pub fn finish(&mut self, pointer_up: bool) -> Option<CommentRange> {
        let release = if self.dragging == Some(Dragging::Add) && pointer_up {
            self.selection
        } else {
            None
        };
        self.dragging = None;
        release
    }
}

/// Where a line annotation places: the side and last line of its range, or
/// the file row for whole-file annotations.
pub fn annotation_last_line(item: &SourcedAnnotation) -> (DiffSide, u32) {
    match &item.annotation.place {
        AnnotationPlace::File => (DiffSide::R, 0),
        AnnotationPlace::Line { side, end_line, .. } => (*side, *end_line),
    }
}

/// Whether collapsed lines of a gap hide a line of one side, re-exported for callers.
pub use crate::units::u048a::diff_rows::hides_line;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{ForgeDiffHunk, ForgeFileLayer};

    fn file() -> ForgeDiffFile {
        ForgeDiffFile {
            path: "src/main.rs".into(),
            previous_path: None,
            status: ForgeDiffStatus::Modified,
            binary: false,
            oversized: false,
            untracked: false,
            additions: 3,
            deletions: 2,
            hunks: vec![ForgeDiffHunk {
                old_start: 10,
                old_lines: 5,
                new_start: 10,
                new_lines: 6,
                lines: vec![],
            }],
            layer: ForgeFileLayer::Implementation,
            digest: "abc".into(),
        }
    }

    #[test]
    fn counts_binary_and_lines() {
        let mut f = file();
        let CountsLabel::Lines { added, deleted } = counts(&f, "en") else {
            panic!("lines");
        };
        assert_eq!(added, "+3");
        assert_eq!(deleted, "−2");
        f.binary = true;
        assert!(matches!(counts(&f, "en"), CountsLabel::Binary(_)));
    }

    #[test]
    fn maximum_line_covers_hunks_and_text() {
        let f = file();
        assert_eq!(maximum_line(&f, None), 15);
        assert_eq!(maximum_line(&f, Some(&vec!["x".to_string(); 120])), 120);
        assert_eq!(number_width_ch(9), 2);
        assert_eq!(number_width_ch(120), 3);
    }

    #[test]
    fn in_hunks_bounds() {
        let f = file();
        assert!(in_hunks(&f, &[0], DiffSide::L, 10));
        assert!(in_hunks(&f, &[0], DiffSide::L, 14));
        assert!(!in_hunks(&f, &[0], DiffSide::L, 15));
        assert!(in_hunks(&f, &[0], DiffSide::R, 15));
        assert!(!in_hunks(&f, &[0], DiffSide::R, 16));
    }

    #[test]
    fn single_side_follows_status() {
        let mut f = file();
        assert_eq!(single_side(&f), None);
        f.status = ForgeDiffStatus::Added;
        assert_eq!(single_side(&f), Some(DiffSide::R));
        f.status = ForgeDiffStatus::Deleted;
        assert_eq!(single_side(&f), Some(DiffSide::L));
    }

    #[test]
    fn group_annotations_split() {
        use crate::units::u048a::annotations::ForgeLineAnnotation;
        let f = file();
        let on_line = SourcedAnnotation {
            source: "a".into(),
            annotation: ForgeLineAnnotation {
                key: "1".into(),
                place: AnnotationPlace::Line {
                    side: DiffSide::R,
                    start_line: 3,
                    end_line: 4,
                },
                digest: None,
                version: "1".into(),
            },
        };
        let mut whole = on_line.clone();
        whole.annotation.key = "2".into();
        whole.annotation.place = AnnotationPlace::File;
        let mut stale = on_line.clone();
        stale.annotation.key = "3".into();
        stale.annotation.digest = Some("other".into());
        let items = vec![on_line.clone(), whole, stale];
        // Unknown limit shows nothing.
        assert_eq!(
            group_annotations(&f, Some(&items), None),
            FileAnnotations::default()
        );
        let grouped = group_annotations(&f, Some(&items), Some(2));
        assert_eq!(grouped.lines.len(), 1);
        assert_eq!(grouped.file.len(), 1);
        assert!(grouped.outdated.is_empty());
        assert_eq!(grouped.hidden, 1);
        let grouped = group_annotations(&f, Some(&items), Some(3));
        assert_eq!(grouped.outdated.len(), 1);
        assert_eq!(grouped.hidden, 0);
    }

    #[test]
    fn range_key_format() {
        let range = CommentRange {
            side: DiffSide::R,
            start_line: 3,
            end_line: 4,
        };
        assert_eq!(range_key(&range), "R3-4");
        assert!(covers(&range, DiffSide::R, 3));
        assert!(covers(&range, DiffSide::R, 4));
        assert!(!covers(&range, DiffSide::R, 5));
        assert!(!covers(&range, DiffSide::L, 3));
    }

    #[test]
    fn file_name_and_tooltip() {
        assert_eq!(file_name("src/main.rs"), "main.rs");
        assert_eq!(file_name("main.rs"), "main.rs");
        let mut f = file();
        assert_eq!(path_tooltip(&f), "src/main.rs");
        f.previous_path = Some("src/old.rs".into());
        assert_eq!(path_tooltip(&f), "src/old.rs → src/main.rs");
    }

    #[test]
    fn line_selection_refuses_ranges_outside_hunks() {
        let f = file();
        let mut selection = LineSelection::new();
        // Line 1 is outside the hunk (10..=14 on the left): refused.
        assert!(!selection.choose(&f, DiffSide::L, 1, false));
        assert!(selection.selection.is_none());
        assert!(selection.choose(&f, DiffSide::L, 10, false));
        // Extending within the same hunk widens the range.
        assert!(selection.choose(&f, DiffSide::L, 13, true));
        assert_eq!(
            selection.selection,
            Some(CommentRange {
                side: DiffSide::L,
                start_line: 10,
                end_line: 13,
            })
        );
        // Extending beyond the hunk keeps the previous range.
        assert!(!selection.choose(&f, DiffSide::L, 15, true));
        assert_eq!(selection.selection.unwrap().end_line, 13);
        // Compose clears for the next range.
        selection.compose();
        assert!(selection.selection.is_none());
        assert!(selection.origin.is_none());
    }

    #[test]
    fn extend_add_follows_the_starting_side() {
        let f = file();
        let mut selection = LineSelection::new();
        assert!(selection.choose(&f, DiffSide::L, 10, false));
        selection.dragging = Some(Dragging::Add);
        // The right-side line must not extend a left-side drag.
        assert!(!selection.extend_add(&f, 1, None, Some(12)));
        assert!(selection.extend_add(&f, 1, Some(12), None));
        assert_eq!(selection.selection.unwrap().end_line, 12);
        // Releasing finishes the drag and yields the range once.
        let released = selection.finish(true);
        assert!(released.is_some());
        assert!(selection.dragging.is_none());
        assert!(selection.finish(true).is_none());
    }

    #[test]
    fn gap_row_kinds() {
        use crate::units::u048a::diff_rows::GapEdge;
        assert_eq!(gap_row_kind(None, GapEdge::Trailing), GapRowKind::Whole);
        assert_eq!(gap_row_kind(Some(20), GapEdge::Middle), GapRowKind::Whole);
        assert_eq!(
            gap_row_kind(Some(21), GapEdge::Middle),
            GapRowKind::Steps {
                down: true,
                up: true
            }
        );
        assert_eq!(
            gap_row_kind(Some(21), GapEdge::Leading),
            GapRowKind::Steps {
                down: false,
                up: true
            }
        );
        assert_eq!(
            gap_row_kind(Some(21), GapEdge::Trailing),
            GapRowKind::Steps {
                down: true,
                up: false
            }
        );
    }
}
