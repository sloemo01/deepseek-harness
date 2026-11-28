//! Menu-submenu and modal-layer behavior models.
//!
//! Browser hit-testing/focus are represented as host-provided facts. Ownership,
//! focus restoration, pointer grace, paging, and key routing match the hooks.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubmenuState {
    pub open_key: Option<String>,
    pub hidden: bool,
    pub needs_page: bool,
    pub page: usize,
    pub pointer: Option<(f32, f32)>,
    pub pointer_grace_until_ms: u64,
}

impl Default for SubmenuState {
    fn default() -> Self {
        Self {
            open_key: None,
            hidden: false,
            needs_page: false,
            page: 0,
            pointer: None,
            pointer_grace_until_ms: 0,
        }
    }
}

pub const SUBMENU_POINTER_GRACE_MS: u64 = 400;

impl SubmenuState {
    pub fn open_child(&mut self, key: impl Into<String>) {
        self.open_key = Some(key.into());
        self.hidden = false;
    }

    pub fn close(&mut self) {
        self.open_key = None;
        self.hidden = false;
        self.page = 0;
    }

    /// `needsPage` when measured submenu height overflows the available viewport.
    pub fn measure(&mut self, content_height: f32, viewport_height: f32, page_capacity: usize) {
        self.needs_page = content_height > viewport_height && page_capacity > 0;
        if !self.needs_page {
            self.page = 0;
        }
    }

    pub fn set_pointer(&mut self, x: f32, y: f32, now_ms: u64) {
        self.pointer = Some((x, y));
        self.pointer_grace_until_ms = now_ms + SUBMENU_POINTER_GRACE_MS;
    }

    pub fn within_grace(&self, now_ms: u64) -> bool {
        now_ms <= self.pointer_grace_until_ms
    }

    /// Collapse only from a root-row pointer hit; moving inside the submenu or
    /// the diagonal grace corridor retains the open child.
    pub fn collapse_from(
        &mut self,
        x: f32,
        y: f32,
        now_ms: u64,
        in_root_row: bool,
        in_submenu: bool,
    ) -> bool {
        if in_root_row && !in_submenu && !self.within_grace(now_ms) {
            self.close();
            true
        } else {
            let _ = (x, y);
            false
        }
    }
}

pub const MENU_POPUP_SELECTOR: &str = "[data-menu-popup], [role=\"menu\"]";
pub const MODAL_SELECTOR: &str = "[role=\"dialog\"], [data-modal]";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LayerKind {
    Modal,
    Menu,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayerEntry {
    pub id: u64,
    pub kind: LayerKind,
    pub foreground: bool,
}

/// Per-window modal/menu stack. Menus above a modal own dismissal first;
/// `close_top_modal` refuses when a menu is foreground or a menu sits higher.
#[derive(Clone, Debug, Default)]
pub struct ModalLayerModel {
    pub next_id: u64,
    pub stack: Vec<LayerEntry>,
    pub focused_before: HashMap<u64, u64>,
    pub focused_inside: HashMap<u64, u64>,
}

impl ModalLayerModel {
    pub fn register(&mut self, kind: LayerKind) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.stack.push(LayerEntry {
            id,
            kind,
            foreground: true,
        });
        id
    }

    pub fn unregister(&mut self, id: u64) -> Option<u64> {
        let restore = self
            .focused_before
            .remove(&id)
            .or_else(|| self.focused_inside.remove(&id));
        self.stack.retain(|entry| entry.id != id);
        restore
    }

    pub fn remember_previous_focus(&mut self, modal: u64, focus: u64) {
        self.focused_before.insert(modal, focus);
    }

    pub fn remember_modal_focus(&mut self, modal: u64, focus: u64) {
        self.focused_inside.insert(modal, focus);
    }

    pub fn top(&self) -> Option<&LayerEntry> {
        self.stack.last()
    }

    pub fn top_modal(&self) -> Option<&LayerEntry> {
        self.stack
            .iter()
            .rev()
            .find(|entry| entry.kind == LayerKind::Modal)
    }

    pub fn is_top_modal(&self, id: u64) -> bool {
        self.top_modal().is_some_and(|entry| entry.id == id)
    }

    /// The oracle closes only the topmost foreground modal. Higher nested menu
    /// layers consume Escape first and therefore prevent closing.
    pub fn close_top_modal(&mut self) -> Option<u64> {
        let top = self.top()?.clone();
        if top.kind != LayerKind::Modal || !top.foreground {
            return None;
        }
        self.stack.pop();
        Some(top.id)
    }

    pub fn is_behind_modal(&self, id: u64) -> bool {
        let Some(position) = self.stack.iter().position(|entry| entry.id == id) else {
            return false;
        };
        self.stack[position + 1..]
            .iter()
            .any(|entry| entry.kind == LayerKind::Modal)
    }

    /// Escape guard: composing, repeated, or modified keystrokes do not close.
    pub fn escape_allowed(
        composing: bool,
        repeat: bool,
        ctrl: bool,
        alt: bool,
        meta: bool,
        shift: bool,
    ) -> bool {
        !(composing || repeat || ctrl || alt || meta || shift)
    }

    /// Focus-trap Tab cycling across the ordered focusables supplied by the host.
    pub fn trap_tab(current: Option<usize>, count: usize, shift: bool) -> Option<usize> {
        if count == 0 {
            return None;
        }
        Some(match current {
            None if shift => count - 1,
            None => 0,
            Some(index) if shift => {
                if index == 0 {
                    count - 1
                } else {
                    index - 1
                }
            }
            Some(index) => (index + 1) % count,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modal_escape_ownership_is_stack_exact() {
        let mut model = ModalLayerModel::default();
        let modal = model.register(LayerKind::Modal);
        let menu = model.register(LayerKind::Menu);
        assert_eq!(model.close_top_modal(), None);
        assert_eq!(model.unregister(menu), None);
        assert_eq!(model.close_top_modal(), Some(modal));
        assert!(model.stack.is_empty());
    }

    #[test]
    fn focus_trap_cycles_both_directions() {
        assert_eq!(ModalLayerModel::trap_tab(None, 3, false), Some(0));
        assert_eq!(ModalLayerModel::trap_tab(None, 3, true), Some(2));
        assert_eq!(ModalLayerModel::trap_tab(Some(2), 3, false), Some(0));
        assert_eq!(ModalLayerModel::trap_tab(Some(0), 3, true), Some(2));
    }

    #[test]
    fn submenu_collapses_only_from_root_after_grace() {
        let mut state = SubmenuState::default();
        state.open_child("child");
        state.set_pointer(10.0, 10.0, 100);
        assert!(!state.collapse_from(1.0, 1.0, 200, true, false));
        assert!(state.collapse_from(1.0, 1.0, 501, true, false));
        assert_eq!(state.open_key, None);
    }
}
