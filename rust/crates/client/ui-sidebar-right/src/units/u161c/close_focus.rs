//! Focus continuity after a committed close.

use std::rc::Rc;

/// Environment adapter for pane root focus. `focus_visible` must focus without scrolling.
pub trait CloseFocusHost {
    fn focus_visible(&self, pane_element: usize);
}

/// Candidate facts captured immediately before close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloseFocusCandidate {
    pub pane_element: usize,
    pub pane_id_unchanged: bool,
    pub still_visible: bool,
    pub still_docked: bool,
}

/// Browser behavior waits one task, then one animation frame. In GPUI the
/// caller performs those scheduling hops and invokes this pure decision.
pub fn close_focus_target(
    before_element: usize,
    before_host_docked: bool,
    after: Option<CloseFocusCandidate>,
) -> Option<usize> {
    let after = after?;
    if !before_host_docked
        || !after.pane_id_unchanged
        || !after.still_visible
        || !after.still_docked
    {
        return None;
    }
    (after.pane_element == before_element).then_some(before_element)
}

/// Apply the decision through the environment adapter.
pub fn restore_close_focus(host: &Rc<dyn CloseFocusHost>, target: Option<usize>) {
    if let Some(element) = target {
        host.focus_visible(element);
    }
}
