//! Dependency-free protocol names, geometry, release policy tables, and stylesheet
//! constants shared by the native Desktop shell.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Lifecycle protocol generation recorded in Desktop release metadata.
pub const DESKTOP_HOST_PROTOCOL_VERSION: u8 = 5;

/// IPC names shared with the isolated mandatory-update surface.
pub mod mandatory_ipc {
    pub const STATUS: &str = "dsh-desktop:mandatory-status";
    pub const STATE: &str = "dsh-desktop:mandatory-state";
    pub const ACTION: &str = "dsh-desktop:mandatory-action";
}

/// Private desktop Platform bridge channel names.
pub mod platform_ipc {
    pub const BOOTSTRAP: &str = "dsh-platform:bootstrap";
    pub const LOCALE_CHANGED: &str = "dsh-platform:locale-changed";
    pub const OPEN: &str = "dsh-platform:open";
    pub const BOUNDS: &str = "dsh-platform:bounds";
    pub const CLOSE: &str = "dsh-platform:close";
}

/// Resolved Platform language; Desktop resolves the system preference before sending it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum PlatformLocale {
    #[serde(rename = "en_US")]
    EnUs,
    #[serde(rename = "zh_CN")]
    ZhCn,
}

impl PlatformLocale {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EnUs => "en_US",
            Self::ZhCn => "zh_CN",
        }
    }
}

/// Windows application titlebar height in device-independent pixels.
pub const WINDOWS_TITLEBAR_HEIGHT: f32 = 40.0;

/// A patch shared with the workspace, excluded from runtime installation, or supplied only to Desktop.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DesktopRuntimePatch {
    Shared {
        reason: &'static str,
    },
    WorkspaceOnly {
        reason: &'static str,
    },
    RuntimeOnly {
        path: &'static str,
        reason: &'static str,
    },
}

/// Every workspace patch requires an explicit Desktop decision.
pub const DESKTOP_RUNTIME_PATCHES: &[(&str, DesktopRuntimePatch)] = &[
    (
        "@botiverse/oar@0.67.0",
        DesktopRuntimePatch::WorkspaceOnly {
            reason: "Patched OAR adapters are embedded in the provider bundle.",
        },
    ),
    (
        "@earendil-works/pi-ai@1.3.0",
        DesktopRuntimePatch::Shared {
            reason: "Runtime providers need the streamed argument parsing fix.",
        },
    ),
    (
        "@electron/osx-sign@1.3.3",
        DesktopRuntimePatch::WorkspaceOnly {
            reason: "Signing executes on the build host.",
        },
    ),
    (
        "@fortune-sheet/core@1.0.4",
        DesktopRuntimePatch::WorkspaceOnly {
            reason: "Patched spreadsheet code is embedded in the client bundle.",
        },
    ),
    (
        "@fortune-sheet/react@1.0.4",
        DesktopRuntimePatch::WorkspaceOnly {
            reason: "Patched spreadsheet code is embedded in the client bundle.",
        },
    ),
    (
        "@yao-pkg/pkg@6.21.0",
        DesktopRuntimePatch::WorkspaceOnly {
            reason: "The executable packer executes on the build host.",
        },
    ),
    (
        "app-builder-lib@26.17.0",
        DesktopRuntimePatch::WorkspaceOnly {
            reason: "DMG format validation executes on the build host.",
        },
    ),
    (
        "exceljs@4.4.0",
        DesktopRuntimePatch::WorkspaceOnly {
            reason: "The patched parser is embedded in the client bundle and worker.",
        },
    ),
    (
        "lexical@0.49.0",
        DesktopRuntimePatch::WorkspaceOnly {
            reason: "The patched editor is embedded in the client bundle.",
        },
    ),
    (
        "mdast-util-gfm-autolink-literal@2.0.1",
        DesktopRuntimePatch::WorkspaceOnly {
            reason: "The patched Markdown parser is embedded in the client bundle.",
        },
    ),
    (
        "micromark-extension-gfm-autolink-literal@2.1.0",
        DesktopRuntimePatch::WorkspaceOnly {
            reason: "The patched Markdown parser is embedded in the client bundle.",
        },
    ),
    (
        "node-pty@1.2.0-beta.15",
        DesktopRuntimePatch::Shared {
            reason: "Runtime terminals need helper resolution and Windows worker cleanup.",
        },
    ),
];

/// Reviewed Desktop dependency constraints, independent of patch selection.
pub const DESKTOP_RUNTIME_DEPENDENCY_OVERRIDES: &[(&str, &str)] =
    &[("@earendil-works/pi-ai@^1.3.0", "1.3.0")];

/// Shared tint for full-window Desktop surfaces; native material owns the blur.
pub const WINDOW_MATERIAL_CSS: &str = r#"/* Shared tint for full-window Desktop surfaces; native material owns the blur. */
:root {
  /* Native macOS vibrancy supplies the blur; this is only the foreground tint. */
  --dsw-desktop-window-tint: color-mix(in srgb, rgb(255 255 255) 40%, transparent);
}

@media (prefers-color-scheme: dark) {
  :root:not([data-ds-theme-source]) { --dsw-desktop-window-tint: color-mix(in srgb, rgb(24 25 28) 50%, transparent); }
}

body[data-ds-dark-theme] { --dsw-desktop-window-tint: color-mix(in srgb, rgb(24 25 28) 50%, transparent); }
"#;

/// Mandatory-update dialog stylesheet preserved verbatim as the migration oracle for
/// the native presenter. The GPUI implementation consumes the same measurements and
/// semantic colors rather than evaluating CSS.
pub const MANDATORY_UPDATE_CSS: &str = r#"#status, #version { margin-top: 12px; color: var(--dsw-alias-label-secondary); }
#status:empty, #version:empty { display: none; }
#error { margin-top: 12px; color: var(--dsw-alias-state-error-primary); }
#address { display: block; width: 100%; margin-top: 4px; padding: 8px; border: 1px solid var(--dsw-alias-border-l2); border-radius: 8px; background: var(--dsw-alias-markdown-code-block); font: 12px/20px monospace; color: var(--dsw-alias-label-secondary); overflow-wrap: anywhere; resize: vertical; }
#actions button:not(.primary) { min-height: 32px; padding: 5px 8px; color: var(--dsw-alias-label-secondary); background: transparent; }
#update, #refresh { border-radius: 100px; }
#fallback { border-top: 1px solid var(--dsw-alias-border-l2); margin-top: 12px; padding-top: 12px; }
#fallback p, #manual-copy { font-size: 12px; line-height: 20px; color: var(--dsw-alias-label-secondary); }
#copy { min-height: 32px; padding: 3px 0; background: transparent; color: var(--dsw-alias-link); font-size: 12px; }
#copy-message { color: var(--dsw-alias-state-error-primary) !important; }
#manual-copy { display: block; margin-top: 8px; }
#progress { display: block; width: 100%; height: 4px; margin-top: 12px; border: 0; appearance: none; -webkit-appearance: none; background: var(--dsw-alias-border-l2); accent-color: var(--dsw-alias-button-primary-fill); }

#progress::-webkit-progress-bar { background: var(--dsw-alias-border-l2); }
#progress::-webkit-progress-value { background: var(--dsw-alias-button-primary-fill); }
#progress::-moz-progress-bar { background: var(--dsw-alias-button-primary-fill); }
@media (hover: hover) {
  #actions button:not(.primary):hover:not(:disabled), #copy:hover:not(:disabled) { background: var(--dsw-alias-interactive-bg-hover); }
}
"#;

/// Measurements and semantic tokens extracted from `mandatory-update.css` in a form
/// a GPUI presenter can consume without a browser engine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MandatoryUpdateStyle {
    pub status_margin_top: f32,
    pub error_margin_top: f32,
    pub address_margin_top: f32,
    pub address_padding: f32,
    pub address_border_width: f32,
    pub address_radius: f32,
    pub small_font_size: f32,
    pub small_line_height: f32,
    pub secondary_button_min_height: f32,
    pub secondary_button_padding_y: f32,
    pub secondary_button_padding_x: f32,
    pub pill_radius: f32,
    pub fallback_gap: f32,
    pub copy_min_height: f32,
    pub progress_height: f32,
    pub progress_margin_top: f32,
}

pub const MANDATORY_UPDATE_STYLE: MandatoryUpdateStyle = MandatoryUpdateStyle {
    status_margin_top: 12.0,
    error_margin_top: 12.0,
    address_margin_top: 4.0,
    address_padding: 8.0,
    address_border_width: 1.0,
    address_radius: 8.0,
    small_font_size: 12.0,
    small_line_height: 20.0,
    secondary_button_min_height: 32.0,
    secondary_button_padding_y: 5.0,
    secondary_button_padding_x: 8.0,
    pill_radius: 100.0,
    fallback_gap: 12.0,
    copy_min_height: 32.0,
    progress_height: 4.0,
    progress_margin_top: 12.0,
};

/// Whether the shell document currently applies the dark palette. This is the exact
/// state transition owned by `renderer/shell-theme.js`: apply once at startup, then
/// follow operating-system changes until page teardown unsubscribes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ShellTheme {
    dark: bool,
    subscribed: bool,
}

impl ShellTheme {
    /// Apply the initial operating-system palette and subscribe to later changes.
    pub fn connect(system_dark: bool) -> Self {
        Self {
            dark: system_dark,
            subscribed: true,
        }
    }

    /// Handle one operating-system palette change while subscribed.
    pub fn system_palette_changed(&mut self, system_dark: bool) {
        if self.subscribed {
            self.dark = system_dark;
        }
    }

    /// `pagehide` removes the palette listener once; the final body attribute remains.
    pub fn pagehide(&mut self) {
        self.subscribed = false;
    }

    /// Value of the body `data-ds-dark-theme` attribute.
    pub fn dark_theme_attribute(self) -> bool {
        self.dark
    }

    pub fn is_subscribed(self) -> bool {
        self.subscribed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_theme_tracks_system_until_pagehide() {
        let mut theme = ShellTheme::connect(false);
        assert!(!theme.dark_theme_attribute());
        theme.system_palette_changed(true);
        assert!(theme.dark_theme_attribute());
        theme.pagehide();
        theme.system_palette_changed(false);
        assert!(theme.dark_theme_attribute());
        assert!(!theme.is_subscribed());
    }
}
