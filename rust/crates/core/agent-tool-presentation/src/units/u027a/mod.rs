//! Tool presentation selector compatibility plugin (`native` vs `ptc`).
//!
//! Ported from `packages/core/agent-tool-presentation/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Cordis plugin name.
pub const PLUGIN_NAME: &str = "tool-presentation";

/// The form an agent's model sees: `native` sends every visible schema,
/// `ptc` sends only `run_code` plus a generated SDK.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum ToolPresentationMode {
    Native,
    Ptc,
}

/// Plugin config. `mode` is required rather than defaulted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ToolPresentationConfig {
    pub mode: ToolPresentationMode,
}

/// Narrow facade for mounting the chosen executor into a scope.
pub trait ToolPresentationMount {
    fn mount_native_executor(&mut self);
    fn mount_ptc_executor(&mut self);
}

/// Apply the tool presentation selection to the mounting scope.
pub fn apply_tool_presentation(
    target: &mut impl ToolPresentationMount,
    config: ToolPresentationConfig,
) {
    match config.mode {
        ToolPresentationMode::Native => target.mount_native_executor(),
        ToolPresentationMode::Ptc => target.mount_ptc_executor(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Recorder {
        native: usize,
        ptc: usize,
    }

    impl ToolPresentationMount for Recorder {
        fn mount_native_executor(&mut self) {
            self.native += 1;
        }
        fn mount_ptc_executor(&mut self) {
            self.ptc += 1;
        }
    }

    #[test]
    fn selects_exact_executor() {
        let mut rec = Recorder::default();
        apply_tool_presentation(
            &mut rec,
            ToolPresentationConfig {
                mode: ToolPresentationMode::Native,
            },
        );
        apply_tool_presentation(
            &mut rec,
            ToolPresentationConfig {
                mode: ToolPresentationMode::Ptc,
            },
        );
        assert_eq!(rec.native, 1);
        assert_eq!(rec.ptc, 1);
    }
}
