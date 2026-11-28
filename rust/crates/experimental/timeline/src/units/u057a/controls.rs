//! Pause/resume request admission and reconciliation against recorded plan state.

use std::collections::HashSet;

use super::records::{
    Annotation, AnnotationTarget, ControlAction, ControlOutcome, ControlOutcomeStatus,
    ControlTarget, TaskStatus, Tree,
};

/// An elapsed wait permits an explicit retry; it never proves success or failure.
pub const CONTROL_WAIT_MS: f64 = 2.0 * 60_000.0;

fn same_control_target(left: &AnnotationTarget, right: &AnnotationTarget) -> bool {
    match (left, right) {
        (AnnotationTarget::Tree { tree: a }, AnnotationTarget::Tree { tree: b }) => a == b,
        (
            AnnotationTarget::Task { tree: at, task: aa },
            AnnotationTarget::Task { tree: bt, task: ba },
        ) => at == bt && aa == ba,
        _ => false,
    }
}

/// Find the latest request for the exact tree or task.
pub fn latest_control<'a>(
    annotations: &'a [Annotation],
    target: &ControlTarget,
) -> Option<&'a Annotation> {
    let target: AnnotationTarget = target.clone().into();
    annotations
        .iter()
        .rev()
        .find(|item| item.control.is_some() && same_control_target(&item.target, &target))
}

fn contains_task(tree: Option<&Tree>, parent: &str, child: &str) -> bool {
    let mut seen = HashSet::new();
    let mut id = Some(child.to_owned());
    while let Some(current) = id {
        if seen.contains(&current) {
            break;
        }
        if current == parent {
            return true;
        }
        seen.insert(current.clone());
        id = tree
            .and_then(|tree| tree.tasks.iter().find(|task| task.id == current))
            .and_then(|task| task.parent.clone());
    }
    false
}

/// Check whether two requests affect any shared branch.
pub fn control_targets_overlap(
    left: &AnnotationTarget,
    right: &AnnotationTarget,
    trees: &[Tree],
) -> bool {
    let (lt, la) = match left {
        AnnotationTarget::Tree { tree } => (tree, None),
        AnnotationTarget::Task { tree, task } => (tree, Some(task)),
        AnnotationTarget::Report { .. } => return false,
    };
    let (rt, ra) = match right {
        AnnotationTarget::Tree { tree } => (tree, None),
        AnnotationTarget::Task { tree, task } => (tree, Some(task)),
        AnnotationTarget::Report { .. } => return false,
    };
    if lt != rt {
        return false;
    }
    if la.is_none() || ra.is_none() {
        return true;
    }
    let (la, ra) = (la.expect("checked"), ra.expect("checked"));
    let tree = trees.iter().find(|tree| tree.id == *lt);
    contains_task(tree, la, ra) || contains_task(tree, ra, la)
}

/// Find a request that is still within its confirmation period.
pub fn pending_control<'a>(
    annotations: &'a [Annotation],
    target: &ControlTarget,
    trees: &[Tree],
    now: f64,
) -> Option<&'a Annotation> {
    let target: AnnotationTarget = target.clone().into();
    annotations.iter().rev().find(|item| {
        item.control
            .as_ref()
            .is_some_and(|control| control.outcome.is_none())
            && now - item.created_at < CONTROL_WAIT_MS
            && control_targets_overlap(&item.target, &target, trees)
    })
}

/// Derive the addressed leaves rather than treating an aggregate paused label as a stopped subtree.
fn scoped_leaves<'a>(
    tree: &'a Tree,
    target: &ControlTarget,
) -> Option<Vec<&'a super::records::Task>> {
    if let ControlTarget::Task { task, .. } = target {
        if !tree
            .tasks
            .iter()
            .any(|row| row.id == *task && row.status != TaskStatus::Retired)
        {
            return None;
        }
    }
    let mut ids = HashSet::new();
    if let ControlTarget::Task { task, .. } = target {
        ids.insert(task.clone());
    }
    loop {
        let size = ids.len();
        for task in &tree.tasks {
            if task
                .parent
                .as_ref()
                .is_some_and(|parent| ids.contains(parent))
            {
                ids.insert(task.id.clone());
            }
        }
        if ids.len() == size {
            break;
        }
    }
    let parents: HashSet<&str> = tree
        .tasks
        .iter()
        .filter(|task| task.status != TaskStatus::Retired)
        .filter_map(|task| task.parent.as_deref())
        .collect();
    Some(
        tree.tasks
            .iter()
            .filter(|task| {
                task.status != TaskStatus::Retired
                    && !parents.contains(task.id.as_str())
                    && (matches!(target, ControlTarget::Tree { .. }) || ids.contains(&task.id))
            })
            .collect(),
    )
}

/// A receipt confirms recorded plan state, never the absence of external side effects.
pub fn reconcile_control(annotation: &Annotation, trees: &[Tree], at: f64) -> Annotation {
    let Some(control) = &annotation.control else {
        return annotation.clone();
    };
    if matches!(annotation.target, AnnotationTarget::Report { .. })
        || control
            .outcome
            .as_ref()
            .is_some_and(|outcome| outcome.status != ControlOutcomeStatus::Answered)
    {
        return annotation.clone();
    }
    let Some(target) = annotation.target.control() else {
        return annotation.clone();
    };
    let target_tree = match &target {
        ControlTarget::Tree { tree } => tree,
        ControlTarget::Task { tree, .. } => tree,
    };
    let tree = trees.iter().find(|tree| tree.id == *target_tree);
    let leaves = tree.and_then(|tree| scoped_leaves(tree, &target));
    let status = match leaves {
        None => Some(ControlOutcomeStatus::Unavailable),
        Some(leaves) if leaves.is_empty() => Some(ControlOutcomeStatus::Unavailable),
        Some(leaves) => {
            let unfinished: Vec<_> = leaves
                .into_iter()
                .filter(|task| task.status != TaskStatus::Done)
                .collect();
            if unfinished.is_empty() {
                Some(ControlOutcomeStatus::Completed)
            } else if control.action == ControlAction::Pause {
                unfinished
                    .iter()
                    .all(|task| matches!(task.status, TaskStatus::Paused | TaskStatus::Blocked))
                    .then_some(ControlOutcomeStatus::Applied)
            } else {
                unfinished
                    .iter()
                    .any(|task| task.status == TaskStatus::Active)
                    .then_some(ControlOutcomeStatus::Applied)
            }
        }
    };
    let Some(status) = status else {
        return annotation.clone();
    };
    let mut result = annotation.clone();
    result.control = Some(super::records::ControlState {
        outcome: Some(ControlOutcome {
            status,
            at: annotation.created_at.max(at),
        }),
        ..control.clone()
    });
    result
}
