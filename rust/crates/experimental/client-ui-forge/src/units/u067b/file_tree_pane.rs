//! Resizable file-navigation pane geometry and input behavior.

pub const MIN_WIDTH: f32 = 200.0;
pub const MAX_WIDTH: f32 = 600.0;
pub const DIFF_MIN_WIDTH: f32 = 320.0;
pub const INITIAL_WIDTH: f32 = 240.0;
pub const KEYBOARD_STEP: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileTreePosition {
    Right,
    Left,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FileTreePaneGeometry {
    pub width: f32,
    pub maximum: f32,
    pub least: f32,
}

impl Default for FileTreePaneGeometry {
    fn default() -> Self {
        Self {
            width: INITIAL_WIDTH,
            maximum: MAX_WIDTH,
            least: 0.0,
        }
    }
}

impl FileTreePaneGeometry {
    /// Measure the parent. A zero-width retained tab keeps the previous maximum.
    pub fn measure_parent(&mut self, available: f32) {
        if available == 0.0 {
            return;
        }
        self.maximum = (available - DIFF_MIN_WIDTH).clamp(MIN_WIDTH, MAX_WIDTH);
    }

    pub fn floor(&self) -> f32 {
        MIN_WIDTH.max(self.least)
    }

    pub fn top(&self) -> f32 {
        self.floor().max(self.maximum)
    }

    pub fn shown(&self) -> f32 {
        self.width.clamp(self.floor(), self.top())
    }

    pub fn resize(&mut self, next: f32) -> f32 {
        self.width = next.clamp(self.floor(), self.top()).round();
        self.width
    }

    /// Resize from a pointer drag. Right panes narrow as the pointer moves right; left panes widen.
    pub fn drag_to(
        &mut self,
        position: FileTreePosition,
        start_x: f32,
        start_width: f32,
        x: f32,
    ) -> f32 {
        let direction = if position == FileTreePosition::Left {
            1.0
        } else {
            -1.0
        };
        self.resize(start_width + direction * (x - start_x))
    }

    /// Arrow/Home/End behavior of the separator.
    pub fn key_resize(&mut self, position: FileTreePosition, key: &str) -> Option<f32> {
        let direction = if position == FileTreePosition::Left {
            1.0
        } else {
            -1.0
        };
        let next = match key {
            "Home" => self.floor(),
            "End" => self.top(),
            "ArrowRight" => self.shown() + direction * KEYBOARD_STEP,
            "ArrowLeft" => self.shown() - direction * KEYBOARD_STEP,
            _ => return None,
        };
        Some(self.resize(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds_and_keys_match_pane_contract() {
        let mut geometry = FileTreePaneGeometry::default();
        geometry.measure_parent(1000.0);
        assert_eq!(geometry.maximum, 600.0);
        assert_eq!(
            geometry.key_resize(FileTreePosition::Right, "ArrowRight"),
            Some(220.0)
        );
        assert_eq!(
            geometry.key_resize(FileTreePosition::Right, "ArrowLeft"),
            Some(240.0)
        );
        assert_eq!(
            geometry.key_resize(FileTreePosition::Right, "End"),
            Some(600.0)
        );
        assert_eq!(
            geometry.key_resize(FileTreePosition::Right, "Home"),
            Some(200.0)
        );
    }
}
