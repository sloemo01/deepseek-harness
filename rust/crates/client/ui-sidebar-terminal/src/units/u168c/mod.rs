//! Migration unit `u168c`: native sidebar terminal.
//!
//! Implements terminal state presentation, exact OSC palette/reset behavior,
//! cursor contrast selection, typed-input classification, shell-menu rows,
//! rename rules, localized copy and a native GPUI terminal body. Process
//! attachment remains behind the terminal-controller capability seam; this unit
//! owns the sidebar-visible behavior rather than a JavaScript xterm wrapper.

pub mod locales;
pub mod model;
pub mod theme;
pub mod view;

pub use model::{
    LaunchShell, SandboxMode, ShellMenuItem, ShellMenuState, TERMINAL_ID, TERMINAL_KIND,
    TYPED_INPUT_WINDOW_MS, TerminalIssue, TerminalLaunchShells, TerminalPhase,
    TerminalProcessState, TerminalScrollFollow, TerminalStatus, TerminalViewState, fit_grid,
    is_typed_input, rename_commit, shell_menu_items, status_locale_key, terminal_status,
};
pub use theme::{
    TerminalTheme, XTERM_ANSI_COLORS, color_channels, color_index, cursor_colors, luminance,
    opaque_color, osc_color, resolve_cell_color, xterm_indexed_color,
};
pub use view::{
    TerminalBodyView, terminal_copy, terminal_cursor_colors, terminal_row_styled_text,
    terminal_title_parts, terminal_visible_rows,
};
