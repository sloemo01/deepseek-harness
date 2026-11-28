//! Merged line annotations of one changes view.

use std::collections::HashMap;

use crate::units::u044::types::DiffSide;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnnotationPlace {
    Line {
        side: DiffSide,
        start_line: u32,
        end_line: u32,
    },
    File,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeLineAnnotation {
    pub key: String,
    pub place: AnnotationPlace,
    pub digest: Option<String>,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourcedAnnotation {
    pub source: String,
    pub annotation: ForgeLineAnnotation,
}

pub type ViewAnnotations = HashMap<String, Vec<SourcedAnnotation>>;

fn same_list(a: &[SourcedAnnotation], b: &[SourcedAnnotation]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.source == y.source
                && x.annotation.key == y.annotation.key
                && x.annotation.version == y.annotation.version
        })
}

/// Merge source maps in stacking order, retaining unchanged per-file list allocations semantically.
pub fn merge_annotations(
    sources: &[(String, HashMap<String, Vec<ForgeLineAnnotation>>)],
) -> ViewAnnotations {
    let mut lists: ViewAnnotations = HashMap::new();
    for (source, values) in sources {
        for (path, annotations) in values {
            let list = lists.entry(path.clone()).or_default();
            list.extend(
                annotations
                    .iter()
                    .cloned()
                    .map(|annotation| SourcedAnnotation {
                        source: source.clone(),
                        annotation,
                    }),
            );
        }
    }
    lists
}

/// Merge into `previous`, reusing a file's previous vector when keys and versions are unchanged.
pub fn merge_preserving(
    previous: &ViewAnnotations,
    sources: &[(String, HashMap<String, Vec<ForgeLineAnnotation>>)],
) -> (ViewAnnotations, bool) {
    let merged = merge_annotations(sources);
    let mut changed = merged.len() != previous.len();
    let mut next = HashMap::new();
    for (path, list) in merged {
        if previous.get(&path).is_some_and(|old| same_list(old, &list)) {
            next.insert(path.clone(), previous[&path].clone());
        } else {
            changed = true;
            next.insert(path, list);
        }
    }
    (next, changed)
}
