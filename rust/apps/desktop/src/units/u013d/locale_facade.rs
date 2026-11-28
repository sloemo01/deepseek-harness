//! Narrow shell-locale seam used by this unit.
//!
//! The complete desktop locale dictionary is owned by another migration unit.
//! These are exactly the message keys consumed by the files in `u013d`; the
//! integrator must project the full locale owner's values into this struct
//! without renaming or rewording them.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopMessages {
    pub about_product: String,
    pub quit: String,
    pub cancel: String,
    pub quit_title: String,
    pub quit_active_tasks: String,
    pub quit_scheduled_tasks: String,
    pub quit_active_and_scheduled_tasks: String,
    pub startup_failed: String,
    pub fatal_summary: String,
    pub startup_address_in_use: String,
    pub diagnostic_truncated: String,
    pub report_written_to: String,
    pub get_diagnostic_report: String,
    pub report_pending: String,
    pub report_unavailable: String,
    pub report_share_hint: String,
    pub report_reveal_failed: String,
    pub startup_reinstall_advice: String,
    pub exit_application: String,
    pub restart_application: String,
    pub recovery_operation_failed: String,
    pub disable_third_party_plugins: String,
    pub welcome_title: String,
    pub menu_bar: String,
    pub application: String,
    pub edit: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopLocale {
    pub id: String,
    pub messages: DesktopMessages,
}

/// Replace `{name}` placeholders in desktop copy. The oracle formats simple
/// named values and does not interpret nested braces.
pub fn format_desktop_message(template: &str, values: &[(&str, &str)]) -> String {
    let mut output = template.to_owned();
    for (name, value) in values {
        output = output.replace(&format!("{{{name}}}"), value);
    }
    output
}
