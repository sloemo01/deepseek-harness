//! Alternating attention-flash attributes for docked panes.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use dsh_client_ui_dockkit::units::u128a::PaneId;

/// Even/odd values placed in `data-sidebar-right-flash`; alternating values
/// retrigger the CSS animation even when the same pane flashes repeatedly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarFlash {
    Even,
    Odd,
}

impl SidebarFlash {
    pub fn attribute(self) -> &'static str {
        match self {
            Self::Even => "even",
            Self::Odd => "odd",
        }
    }
}

/// Serial and per-pane cancellation state; DOM writes remain host adapters.
pub struct SidebarFlashState {
    serial: Cell<u64>,
    active: HashMap<PaneId, u64>,
}

impl SidebarFlashState {
    pub fn new() -> Self {
        Self {
            serial: Cell::new(0),
            active: HashMap::new(),
        }
    }

    /// Allocate the next flash. Even serials map to `even`, odd to `odd`.
    pub fn begin(&mut self, pane_id: PaneId) -> (u64, SidebarFlash) {
        let serial = self.serial.get() + 1;
        self.serial.set(serial);
        self.active.insert(pane_id, serial);
        (
            serial,
            if serial % 2 == 0 {
                SidebarFlash::Even
            } else {
                SidebarFlash::Odd
            },
        )
    }

    /// Animation end/cancel clears only the matching generation.
    pub fn finish(&mut self, pane_id: &PaneId, serial: u64) -> bool {
        if self.active.get(pane_id).copied() == Some(serial) {
            self.active.remove(pane_id);
            true
        } else {
            false
        }
    }

    pub fn current(&self, pane_id: &PaneId) -> Option<(u64, SidebarFlash)> {
        self.active.get(pane_id).copied().map(|serial| {
            (
                serial,
                if serial % 2 == 0 {
                    SidebarFlash::Even
                } else {
                    SidebarFlash::Odd
                },
            )
        })
    }
}

impl Default for SidebarFlashState {
    fn default() -> Self {
        Self::new()
    }
}

/// Shared flash state used by every pane in one sidebar surface.
pub type SharedSidebarFlash = Rc<std::cell::RefCell<SidebarFlashState>>;
