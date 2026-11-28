//! Skeleton loading model of the changes view.

pub const CODE_WIDTHS: [u64; 12] = [62, 48, 74, 35, 81, 56, 44, 69, 28, 52, 77, 39];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkeletonFile {
    pub path_percent: u64,
    pub lines: usize,
    pub sides: usize,
}

pub const SKELETON_FILES: [SkeletonFile; 4] = [
    SkeletonFile {
        path_percent: 46,
        lines: 7,
        sides: 2,
    },
    SkeletonFile {
        path_percent: 34,
        lines: 4,
        sides: 1,
    },
    SkeletonFile {
        path_percent: 52,
        lines: 0,
        sides: 1,
    },
    SkeletonFile {
        path_percent: 28,
        lines: 0,
        sides: 1,
    },
];

pub fn code_width_percent(line: usize, offset: usize) -> u64 {
    CODE_WIDTHS[(line + offset) % CODE_WIDTHS.len()]
}

pub fn skeleton_columns(file: SkeletonFile, split: bool) -> usize {
    if split && file.sides == 2 { 2 } else { 1 }
}
