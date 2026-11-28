//! Platform-neutral read orchestration for the asynchronous text face.
//!
//! The TypeScript face wires this state machine directly to workspace remotes
//! and abort signals. Rust host transport is an external integration seam, so
//! this module owns the exact generation/mode/version decisions and exposes
//! them without performing IO.

use std::collections::HashMap;

use super::document::DocumentLoadMode;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadCommand {
    None,
    Reset,
    Loading {
        mode: DocumentLoadMode,
        observed_version: Option<String>,
        content_renderer_id: Option<String>,
    },
    Forget,
    CancelActive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageSettlement {
    Ignore,
    Fail,
    Keep { version: String },
    RestartFromFirstPage,
}

#[derive(Clone, Debug)]
pub struct TabReads {
    pub generation: u64,
    pub version: Option<String>,
    pub mode: DocumentLoadMode,
    pub renderer_id: Option<String>,
    pub active_operation: u64,
}

impl Default for TabReads {
    fn default() -> Self {
        Self {
            generation: 0,
            version: None,
            mode: DocumentLoadMode::TextPages,
            renderer_id: None,
            active_operation: 0,
        }
    }
}

/// One preview face's tab read records.
#[derive(Default)]
pub struct TextReadCoordinator {
    tabs: HashMap<String, TabReads>,
}

impl TextReadCoordinator {
    pub fn reads_of(&mut self, tab_id: &str) -> &mut TabReads {
        self.tabs.entry(tab_id.to_owned()).or_default()
    }

    /// Switch display mode. A mode or renderer transition aborts the active
    /// logical operation, increments generation, clears version, and resets
    /// content so no old settlement can write into the new display.
    pub fn mode_of(
        &mut self,
        tab_id: &str,
        mode: DocumentLoadMode,
        renderer_id: Option<String>,
    ) -> Vec<ReadCommand> {
        let reads = self.reads_of(tab_id);
        if reads.mode == mode && reads.renderer_id == renderer_id {
            return Vec::new();
        }
        reads.active_operation += 1;
        reads.generation += 1;
        reads.version = None;
        reads.mode = mode;
        reads.renderer_id = renderer_id;
        vec![ReadCommand::CancelActive, ReadCommand::Reset]
    }

    /// Begin a load. The returned operation generation must be captured by the
    /// transport future and supplied to settlement methods.
    pub fn begin_load(
        &mut self,
        tab_id: &str,
        mode: DocumentLoadMode,
        renderer_id: Option<String>,
        observed_version: Option<String>,
    ) -> (u64, Vec<ReadCommand>) {
        let mut commands = self.mode_of(tab_id, mode, renderer_id.clone());
        let reads = self.reads_of(tab_id);
        if mode == DocumentLoadMode::BytesComplete {
            reads.active_operation += 1;
            commands.push(ReadCommand::CancelActive);
        }
        commands.push(ReadCommand::Loading {
            mode,
            observed_version,
            content_renderer_id: renderer_id,
        });
        (reads.generation, commands)
    }

    /// Decide one successful page settlement using the exact newer-version
    /// restart rule: pages from two versions never meet past line one.
    pub fn settle_page(
        &mut self,
        tab_id: &str,
        generation: u64,
        offset: u32,
        version: &str,
        ok: bool,
    ) -> PageSettlement {
        let Some(reads) = self.tabs.get_mut(tab_id) else {
            return PageSettlement::Ignore;
        };
        if reads.generation != generation {
            return PageSettlement::Ignore;
        }
        if !ok {
            return PageSettlement::Fail;
        }
        if offset != 1 && reads.version.as_deref().is_some_and(|held| held != version) {
            reads.generation += 1;
            reads.version = None;
            return PageSettlement::RestartFromFirstPage;
        }
        reads.version = Some(version.to_owned());
        PageSettlement::Keep {
            version: version.to_owned(),
        }
    }

    /// Commit complete bytes only for the generation that requested them.
    pub fn settle_complete(
        &mut self,
        tab_id: &str,
        generation: u64,
        operation: u64,
        version: &str,
    ) -> bool {
        let Some(reads) = self.tabs.get_mut(tab_id) else {
            return false;
        };
        if reads.generation != generation || reads.active_operation != operation {
            return false;
        }
        reads.version = Some(version.to_owned());
        true
    }

    /// Drop all bookkeeping for a closed tab. Transport cancellation is the
    /// caller's responsibility because cancellation tokens are integration-owned.
    pub fn forget(&mut self, tab_id: &str) {
        self.tabs.remove(tab_id);
    }

    pub fn generation(&self, tab_id: &str) -> Option<u64> {
        self.tabs.get(tab_id).map(|reads| reads.generation)
    }
}

/// Line navigation math: scroll the minimum amount needed to bring a 1-based
/// target line into the current viewport.
pub fn scroll_to_line(
    scroll_top: f64,
    viewport_height: f64,
    line_height: f64,
    target_line: u32,
) -> f64 {
    if line_height <= 0.0 {
        return scroll_top.max(0.0);
    }
    let top = target_line.saturating_sub(1) as f64 * line_height;
    let bottom = top + line_height;
    if top < scroll_top {
        top
    } else if bottom > scroll_top + viewport_height {
        (bottom - viewport_height).max(0.0)
    } else {
        scroll_top.max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_switch_invalidates_generation_and_resets_content() {
        let mut face = TextReadCoordinator::default();
        let (first, commands) =
            face.begin_load("tab", DocumentLoadMode::TextPages, None, Some("v".into()));
        assert_eq!(first, 0);
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, ReadCommand::Loading { .. }))
        );
        assert!(
            face.mode_of("tab", DocumentLoadMode::BytesComplete, None)
                .contains(&ReadCommand::Reset)
        );
        assert_eq!(face.generation("tab"), Some(1));
        assert_eq!(
            face.settle_page("tab", first, 1, "1", true),
            PageSettlement::Ignore
        );
    }

    #[test]
    fn newer_version_past_first_line_restarts_instead_of_mixing_pages() {
        let mut face = TextReadCoordinator::default();
        let (generation, _) = face.begin_load("tab", DocumentLoadMode::TextPages, None, None);
        assert_eq!(
            face.settle_page("tab", generation, 1, "v1", true),
            PageSettlement::Keep {
                version: "v1".into()
            }
        );
        assert_eq!(
            face.settle_page("tab", generation, 101, "v2", true),
            PageSettlement::RestartFromFirstPage
        );
    }

    #[test]
    fn line_navigation_scrolls_only_when_target_is_outside_viewport() {
        assert_eq!(scroll_to_line(0.0, 100.0, 20.0, 3), 0.0);
        assert_eq!(scroll_to_line(0.0, 100.0, 20.0, 6), 20.0);
        assert_eq!(scroll_to_line(100.0, 100.0, 20.0, 2), 20.0);
    }
}
