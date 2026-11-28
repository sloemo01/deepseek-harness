use dsh_client_ui_primitives::units::{
    u129c::SettingsFormShell as ModelShell,
    u131c::{SettingsFormShell as ChromeShell, settings_save_blocked},
};

fn chrome_accepts(shell: ChromeShell) -> bool {
    settings_save_blocked(shell)
}

#[test]
fn model_shell_is_the_chrome_shell() {
    let mut shell = ModelShell {
        available: true,
        writable: true,
        dirty: true,
        invalid: false,
        saving: false,
        failed: false,
    };
    assert!(!chrome_accepts(shell));

    shell.invalid = true;
    assert!(chrome_accepts(shell));
}
