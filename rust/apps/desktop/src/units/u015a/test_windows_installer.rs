//! Rust port of the deterministic logic in `apps/desktop/scripts/test-windows-installer.mjs`:
//! run identity generation, installer environment assembly, payload script rendering, and
//! installer caption-color extraction. Process orchestration (PowerShell, electron-builder,
//! NSIS compilation) is inherently host-specific and integrates through the packaging-run
//! supervisor in this same unit.

use std::collections::BTreeMap;

/// Identity facts for one isolated installer test run.
pub struct InstallerTestIdentity {
    pub guid: String,
    pub id: String,
    pub product_name: String,
    pub package_name: String,
}

/// Generate run identity exactly as the oracle: random UUID, dashes stripped, product and
/// package names scoped per run.
pub fn installer_test_identity() -> InstallerTestIdentity {
    let guid = dsh_prelude::uuid::Uuid::new_v4().to_string();
    installer_test_identity_for(guid)
}

pub fn installer_test_identity_for(guid: String) -> InstallerTestIdentity {
    let id = guid.replace('-', "");
    let product_name = format!("Harness Installer Test {}", &id[..8]);
    let package_name = format!("@harness-installer-test-{}/app-{id}", &id[..8]);
    InstallerTestIdentity {
        guid,
        id,
        product_name,
        package_name,
    }
}

/// Environment variables assigned for the isolated test build, in oracle shape.
pub fn installer_test_environment(
    identity: &InstallerTestIdentity,
    signing_environment: &BTreeMap<String, String>,
    packaging_run_dir: Option<&str>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    out.insert(
        "DSH_DESKTOP_APP_ID".to_string(),
        format!("com.deepseek.harness.installertest.n{}", identity.id),
    );
    out.insert(
        "DSH_DESKTOP_TARGET_PLATFORM".to_string(),
        "win32".to_string(),
    );
    out.insert("DSH_DESKTOP_TARGET_ARCH".to_string(), "x64".to_string());
    out.insert("DSH_DESKTOP_UNSIGNED".to_string(), "1".to_string());
    out.insert(
        "CSC_IDENTITY_AUTO_DISCOVERY".to_string(),
        "false".to_string(),
    );
    out.insert("ELECTRON_BUILDER_7Z_FILTER".to_string(), "BCJ".to_string());
    out.insert(
        "DSH_DESKTOP_MANDATORY_UPDATE_TEST_ORIGIN".to_string(),
        signing_environment
            .get("DSH_DESKTOP_MANDATORY_UPDATE_TEST_ORIGIN")
            .cloned()
            .unwrap_or_else(|| "https://test.example.com".to_string()),
    );
    out.insert(
        "DSH_DESKTOP_MANDATORY_UPDATE_CONFIG".to_string(),
        signing_environment
            .get("DSH_DESKTOP_MANDATORY_UPDATE_CONFIG")
            .cloned()
            .unwrap_or_else(|| {
                serde_json::json!({ "allowedAuthOrigins": ["https://login.example.com"] })
                    .to_string()
            }),
    );
    if let Some(directory) = packaging_run_dir {
        out.insert(
            "DSH_DESKTOP_PACKAGING_RUN_DIR".to_string(),
            directory.to_string(),
        );
    }
    out
}

/// The NSIS payload script compiled as the test application, byte-identical to the oracle.
pub fn installer_payload_nsi(product_name: &str, payload_dir: &str) -> String {
    format!(
        "Unicode true\n\
         RequestExecutionLevel user\n\
         ManifestDPIAware true\n\
         Name \"{product_name}\"\n\
         OutFile \"{payload_dir}\\{product_name}.exe\"\n\
         SilentInstall silent\n\
         Section\n\
         \x20 FileOpen $0 \"$EXEDIR\\launched.txt\" w\n\
         \x20 FileWrite $0 \"launched\"\n\
         \x20 FileClose $0\n\
         \x20 MessageBox MB_OK \"Installer test application is running.\"\n\
         SectionEnd\n"
    )
}

/// Extract one caption color define from the installer theme source, matching the oracle's
/// line-anchored `!define NAME 0xRRGGBBAA` pattern.
pub fn caption_color(theme_source: &str, name: &str) -> Result<String, String> {
    for line in theme_source.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("!define ") {
            if let Some(value) = rest.strip_prefix(&format!("{name} ")) {
                let value = value.trim();
                if value.len() == 10
                    && value.starts_with("0x")
                    && value[2..].chars().all(|c| c.is_ascii_hexdigit())
                {
                    return Ok(value.to_string());
                }
            }
        }
    }
    Err(format!("Missing installer caption color: {name}"))
}

/// Render matrix of DPI and theme combinations exercised by the render test.
pub fn render_test_matrix() -> Vec<(u32, &'static str, String, String)> {
    let mut matrix = Vec::new();
    for dpi in [96u32, 192] {
        for theme in ["light", "dark"] {
            let brand = if theme == "dark" {
                "brand-dark-2x.bmp"
            } else {
                "brand-2x.bmp"
            };
            let prefix = if theme == "dark" {
                "INSTALLER_DARK_CONTROL"
            } else {
                "INSTALLER_CONTROL"
            };
            matrix.push((dpi, theme, brand.to_string(), prefix.to_string()));
        }
    }
    matrix
}

/// The per-locale include file fed to the production installer configuration.
pub fn installer_include_nsh(
    guid: &str,
    strings_path: &str,
    build_dir: &str,
    installer_nsh: &str,
) -> String {
    format!(
        "!define DSH_COMMAND_MUTEX \"Local\\DSHUninstallTests-{guid}\"\n\
         !define DSH_COMMAND_ENVIRONMENT_KEY \"Software\\DSHUninstallTests\\{guid}\\CommandEnvironment\"\n\
         !define DSH_COMMAND_OWNER_KEY \"Software\\DSHUninstallTests\\{guid}\\CommandOwner\"\n\
         !define DSH_PROTOCOL_KEY \"Software\\Classes\\dsh-test-{guid}\"\n\
         !define INSTALLER_BUILD_DIR \"{build_dir}\"\n\
         !define INSTALLER_STRINGS_FILE \"{strings_path}\"\n\
         !include \"{installer_nsh}\"\n"
    )
}

use dsh_prelude::serde_json;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_shapes_match_oracle() {
        let identity =
            installer_test_identity_for("12345678-1234-1234-1234-1234567890ab".to_string());
        assert_eq!(identity.id, "123456781234123412341234567890ab");
        assert_eq!(identity.product_name, "Harness Installer Test 12345678");
        assert_eq!(
            identity.package_name,
            "@harness-installer-test-12345678/app-123456781234123412341234567890ab"
        );
    }

    #[test]
    fn caption_color_parses_anchored_defines() {
        let theme = "!define INSTALLER_CONTROL_HOVER 0xAABBCCDD\r\n!define OTHER 0x01020304\n";
        assert_eq!(
            caption_color(theme, "INSTALLER_CONTROL_HOVER").unwrap(),
            "0xAABBCCDD"
        );
        assert!(caption_color(theme, "MISSING").is_err());
    }

    #[test]
    fn payload_nsi_contains_product_and_message() {
        let script = installer_payload_nsi("Harness Installer Test abcdefgh", "C:\\payload");
        assert!(script.contains("Name \"Harness Installer Test abcdefgh\""));
        assert!(script.contains("OutFile \"C:\\payload\\Harness Installer Test abcdefgh.exe\""));
        assert!(script.contains("MessageBox MB_OK \"Installer test application is running.\""));
    }

    #[test]
    fn environment_defaults_to_example_origins() {
        let identity = installer_test_identity();
        let env = installer_test_environment(&identity, &BTreeMap::new(), None);
        assert_eq!(
            env.get("DSH_DESKTOP_MANDATORY_UPDATE_TEST_ORIGIN").unwrap(),
            "https://test.example.com"
        );
        assert!(
            env.get("DSH_DESKTOP_MANDATORY_UPDATE_CONFIG")
                .unwrap()
                .contains("login.example.com")
        );
        assert!(!env.contains_key("DSH_DESKTOP_PACKAGING_RUN_DIR"));
    }
}
