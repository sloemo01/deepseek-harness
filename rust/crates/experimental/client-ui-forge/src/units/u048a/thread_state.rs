//! Pure placement/grouping of review threads in the shown diff.

use std::collections::HashMap;

use super::review_threads::{ThreadPlace, ThreadView, place_thread};
use crate::units::u044::types::ForgeReviewThread;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlacedFileThreads {
    pub lines: Vec<(ForgeReviewThread, ThreadPlace)>,
    pub file: Vec<ForgeReviewThread>,
    pub outdated: Vec<ForgeReviewThread>,
    pub unresolved: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlacedThreads {
    pub entries: Vec<(ForgeReviewThread, ThreadPlace)>,
    pub files: HashMap<String, PlacedFileThreads>,
    pub unresolved: HashMap<String, u32>,
}

/// Place every host-order thread, grouping file/outdated/line threads and counting unresolved by path.
pub fn place_threads(threads: &[ForgeReviewThread], view: &ThreadView) -> PlacedThreads {
    let mut result = PlacedThreads::default();
    for thread in threads {
        let place = place_thread(thread, view);
        let group = result.files.entry(thread.path.clone()).or_default();
        match &place {
            ThreadPlace::Line { .. } => group.lines.push((thread.clone(), place.clone())),
            ThreadPlace::File => group.file.push(thread.clone()),
            ThreadPlace::Outdated => group.outdated.push(thread.clone()),
            ThreadPlace::Elsewhere => {}
        }
        if !thread.resolved {
            group.unresolved += 1;
            result
                .unresolved
                .insert(thread.path.clone(), group.unresolved);
        }
        result.entries.push((thread.clone(), place));
    }
    result
}
