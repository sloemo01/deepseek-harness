use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    Pass,
    Fail,
    Gap,
}

impl CheckStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Gap => "gap",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub id: String,
    pub category: String,
    pub status: CheckStatus,
    pub summary: String,
    pub evidence: String,
}

#[derive(Debug, Clone)]
pub struct ValidationReport {
    pub repo_root: PathBuf,
    pub checks: Vec<CheckResult>,
}

impl ValidationReport {
    pub fn passed_count(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| c.status == CheckStatus::Pass)
            .count()
    }

    pub fn failed_count(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| c.status == CheckStatus::Fail)
            .count()
    }

    pub fn gap_count(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| c.status == CheckStatus::Gap)
            .count()
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{\n");
        out.push_str(&format!(
            "  \"repo_root\": \"{}\",\n",
            escape_json(&self.repo_root.display().to_string())
        ));
        out.push_str(&format!("  \"passed\": {},\n", self.passed_count()));
        out.push_str(&format!("  \"failed\": {},\n", self.failed_count()));
        out.push_str(&format!("  \"open_gaps\": {},\n", self.gap_count()));
        out.push_str("  \"checks\": [\n");
        for (i, check) in self.checks.iter().enumerate() {
            let comma = if i + 1 == self.checks.len() { "" } else { "," };
            out.push_str(&format!(
                "    {{\"id\": \"{}\", \"category\": \"{}\", \"status\": \"{}\", \"summary\": \"{}\", \"evidence\": \"{}\"}}{}\n",
                escape_json(&check.id),
                escape_json(&check.category),
                check.status.as_str(),
                escape_json(&check.summary),
                escape_json(&check.evidence),
                comma
            ));
        }
        out.push_str("  ]\n}\n");
        out
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "Platform & Packaging Parity Harness (repo: {})\n",
            self.repo_root.display()
        ));
        out.push_str(&format!(
            "Summary: {} passed, {} failed, {} open parity gaps\n\n",
            self.passed_count(),
            self.failed_count(),
            self.gap_count()
        ));
        for check in &self.checks {
            out.push_str(&format!(
                "[{}] {} ({}) - {} [{}]\n",
                check.status.as_str().to_uppercase(),
                check.id,
                check.category,
                check.summary,
                check.evidence
            ));
        }
        out
    }
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub fn discover_repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .ancestors()
        .nth(4)
        .map(Path::to_path_buf)
        .expect("harness must live under rust/migration/validation/platform-packaging-harness")
}

fn read_file(root: &Path, rel: &str) -> Result<String, String> {
    let path = root.join(rel);
    fs::read_to_string(&path).map_err(|e| format!("failed to read {}: {}", path.display(), e))
}

fn read_bytes(root: &Path, rel: &str) -> Result<Vec<u8>, String> {
    let path = root.join(rel);
    fs::read(&path).map_err(|e| format!("failed to read {}: {}", path.display(), e))
}

fn pass(
    id: &str,
    category: &str,
    summary: impl Into<String>,
    evidence: impl Into<String>,
) -> CheckResult {
    CheckResult {
        id: id.into(),
        category: category.into(),
        status: CheckStatus::Pass,
        summary: summary.into(),
        evidence: evidence.into(),
    }
}

fn fail(
    id: &str,
    category: &str,
    summary: impl Into<String>,
    evidence: impl Into<String>,
) -> CheckResult {
    CheckResult {
        id: id.into(),
        category: category.into(),
        status: CheckStatus::Fail,
        summary: summary.into(),
        evidence: evidence.into(),
    }
}

fn gap(
    id: &str,
    category: &str,
    summary: impl Into<String>,
    evidence: impl Into<String>,
) -> CheckResult {
    CheckResult {
        id: id.into(),
        category: category.into(),
        status: CheckStatus::Gap,
        summary: summary.into(),
        evidence: evidence.into(),
    }
}

pub fn run_validation(root: &Path) -> ValidationReport {
    let mut checks = Vec::new();
    check_window_metrics_parity(root, &mut checks);
    check_desktop_assets(root, &mut checks);
    check_packaging_and_signing(root, &mut checks);
    check_lifecycle_and_update_oracles(root, &mut checks);
    probe_rust_shell_parity_gaps(root, &mut checks);
    ValidationReport {
        repo_root: root.to_path_buf(),
        checks,
    }
}

fn check_window_metrics_parity(root: &Path, checks: &mut Vec<CheckResult>) {
    let ts_main = match read_file(root, "apps/desktop/src/main.ts") {
        Ok(s) => s,
        Err(e) => {
            checks.push(fail(
                "chrome.ts_main_readable",
                "window-chrome",
                e,
                "apps/desktop/src/main.ts",
            ));
            return;
        }
    };
    let ts_win_layout = match read_file(root, "apps/desktop/src/windows-layout.ts") {
        Ok(s) => s,
        Err(e) => {
            checks.push(fail(
                "chrome.ts_windows_layout_readable",
                "window-chrome",
                e,
                "apps/desktop/src/windows-layout.ts",
            ));
            return;
        }
    };
    let rs_metrics = match read_file(root, "rust/crates/ui-prelude/src/metrics.rs") {
        Ok(s) => s,
        Err(e) => {
            checks.push(fail(
                "chrome.rs_metrics_readable",
                "window-chrome",
                e,
                "rust/crates/ui-prelude/src/metrics.rs",
            ));
            return;
        }
    };

    let pairs = [
        (
            "chrome.main_default_size",
            ts_main.contains("width: 1280") && ts_main.contains("height: 820"),
            rs_metrics.contains("DEFAULT_SIZE: (f32, f32) = (1280.0, 820.0)"),
            "Main window default size 1280x820 matches TS oracle",
        ),
        (
            "chrome.main_min_size",
            ts_main.contains("minWidth: 520") && ts_main.contains("minHeight: 600"),
            rs_metrics.contains("MIN_SIZE: (f32, f32) = (520.0, 600.0)"),
            "Main window min size 520x600 matches TS oracle",
        ),
        (
            "chrome.macos_traffic_lights",
            ts_main.contains("trafficLightPosition: { x: 16, y: 18 }"),
            rs_metrics.contains("TRAFFIC_LIGHT_POSITION: (f32, f32) = (16.0, 18.0)"),
            "macOS traffic light position (16, 18) matches TS oracle",
        ),
        (
            "chrome.windows_titlebar_height",
            ts_win_layout.contains("WINDOWS_TITLEBAR_HEIGHT = 40"),
            rs_metrics.contains("WINDOWS_TITLEBAR_HEIGHT: f32 = 40.0"),
            "Windows titlebar height 40px matches TS oracle",
        ),
    ];

    for (id, ts_ok, rs_ok, desc) in pairs {
        if ts_ok && rs_ok {
            checks.push(pass(
                id,
                "window-chrome",
                desc,
                "apps/desktop/src/{main,windows-layout}.ts == rust/crates/ui-prelude/src/metrics.rs",
            ));
        } else {
            checks.push(fail(
                id,
                "window-chrome",
                format!("mismatch (ts_ok={ts_ok}, rs_ok={rs_ok}): {desc}"),
                "rust/crates/ui-prelude/src/metrics.rs",
            ));
        }
    }
}

fn check_desktop_assets(root: &Path, checks: &mut Vec<CheckResult>) {
    const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    const ICO_MAGIC: &[u8] = &[0x00, 0x00, 0x01, 0x00];

    let required_assets = [
        ("apps/desktop/resources/icon.png", Some(PNG_MAGIC)),
        ("apps/desktop/resources/icon-macos.png", Some(PNG_MAGIC)),
        ("apps/desktop/resources/icon-windows.png", Some(PNG_MAGIC)),
        ("apps/desktop/resources/icon.svg", None),
        ("apps/desktop/resources/icon-macos.svg", None),
        ("apps/desktop/resources/icon-windows.svg", None),
        ("apps/desktop/resources/tray-windows.ico", Some(ICO_MAGIC)),
        ("apps/desktop/renderer/assets/welcome-brand.svg", None),
        ("apps/desktop/renderer/update-close.svg", None),
        ("apps/desktop/renderer/assets/window-material.css", None),
        ("apps/desktop/installer/assets/brand.png", Some(PNG_MAGIC)),
        (
            "apps/desktop/installer/assets/brand-2x.png",
            Some(PNG_MAGIC),
        ),
        (
            "apps/desktop/installer/assets/brand-dark.png",
            Some(PNG_MAGIC),
        ),
        (
            "apps/desktop/installer/assets/brand-dark-2x.png",
            Some(PNG_MAGIC),
        ),
        (
            "apps/desktop/installer/assets/uninstaller-sidebar.png",
            Some(PNG_MAGIC),
        ),
    ];

    let inventory = read_file(root, "rust/migration/asset-inventory.json").unwrap_or_default();
    let mut missing = Vec::new();
    let mut bad_magic = Vec::new();
    let mut uncataloged = Vec::new();

    for (rel, magic) in required_assets {
        match read_bytes(root, rel) {
            Ok(bytes) if !bytes.is_empty() => {
                if let Some(m) = magic
                    && !bytes.starts_with(m)
                {
                    bad_magic.push(rel);
                }
                if !inventory.contains(rel) {
                    uncataloged.push(rel);
                }
            }
            _ => missing.push(rel),
        }
    }

    if missing.is_empty() && bad_magic.is_empty() && uncataloged.is_empty() {
        checks.push(pass(
            "assets.desktop_binary_and_inventory",
            "assets",
            format!("All {} required Desktop assets exist, pass PNG/ICO header checks, and appear in asset-inventory.json", required_assets.len()),
            "apps/desktop/{resources,renderer,installer/assets} + rust/migration/asset-inventory.json",
        ));
    } else {
        checks.push(fail(
            "assets.desktop_binary_and_inventory",
            "assets",
            format!("missing={missing:?}, bad_magic={bad_magic:?}, uncataloged={uncataloged:?}"),
            "apps/desktop/{resources,renderer,installer/assets}",
        ));
    }
}

fn check_packaging_and_signing(root: &Path, checks: &mut Vec<CheckResult>) {
    let entitlements =
        read_file(root, "apps/desktop/scripts/macos-entitlements.plist").unwrap_or_default();
    let required_entitlements = [
        "com.apple.security.cs.allow-jit",
        "com.apple.security.cs.allow-unsigned-executable-memory",
        "com.apple.security.cs.disable-library-validation",
        "com.apple.security.device.audio-input",
    ];
    if required_entitlements
        .iter()
        .all(|k| entitlements.contains(k))
    {
        checks.push(pass(
            "packaging.macos_entitlements",
            "packaging",
            "All 4 macOS entitlements keys verified",
            "apps/desktop/scripts/macos-entitlements.plist",
        ));
    } else {
        checks.push(fail(
            "packaging.macos_entitlements",
            "packaging",
            "Missing expected entitlement key(s)",
            "apps/desktop/scripts/macos-entitlements.plist",
        ));
    }

    let builder =
        read_file(root, "apps/desktop/scripts/electron-builder-config.mjs").unwrap_or_default();
    let builder_ok = builder.contains("schemes: ['dsh']")
        && builder.contains("NSMicrophoneUsageDescription")
        && builder.contains("format: 'ULMO'")
        && builder.contains("oneClick: false")
        && builder.contains("perMachine: false")
        && builder.contains("allowElevation: false")
        && builder.contains("'en', 'zh_CN', 'ja', 'es', 'fr', 'de', 'ru', 'pt'");
    if builder_ok {
        checks.push(pass(
            "packaging.builder_oracle_invariants",
            "packaging",
            "dsh protocol, 8 macOS localizations, NSMicrophoneUsageDescription, ULMO DMG, and non-elevated NSIS verified",
            "apps/desktop/scripts/electron-builder-config.mjs",
        ));
    } else {
        checks.push(fail(
            "packaging.builder_oracle_invariants",
            "packaging",
            "One or more packaging invariants missing in electron-builder-config.mjs",
            "apps/desktop/scripts/electron-builder-config.mjs",
        ));
    }

    let nsis_locales = [
        "de_DE.json",
        "en_US.json",
        "es_ES.json",
        "fr_FR.json",
        "ja_JP.json",
        "pt_BR.json",
        "ru_RU.json",
        "zh_CN.json",
    ];
    let missing_locales: Vec<&str> = nsis_locales
        .into_iter()
        .filter(|name| {
            !root
                .join("apps/desktop/installer/locales")
                .join(name)
                .exists()
        })
        .collect();
    if missing_locales.is_empty() {
        checks.push(pass(
            "packaging.windows_nsis_locales",
            "packaging",
            "All 8 Windows NSIS installer locale files present",
            "apps/desktop/installer/locales/*.json",
        ));
    } else {
        checks.push(fail(
            "packaging.windows_nsis_locales",
            "packaging",
            format!("Missing NSIS locales: {missing_locales:?}"),
            "apps/desktop/installer/locales/",
        ));
    }

    let pkg_readme = read_file(root, "apps/desktop/packaging/README.md").unwrap_or_default();
    if pkg_readme.contains("Linux is not a supported Desktop release target") {
        checks.push(pass(
            "packaging.linux_non_release_policy",
            "packaging",
            "Linux non-release policy verified in packaging README",
            "apps/desktop/packaging/README.md",
        ));
    } else {
        checks.push(fail(
            "packaging.linux_non_release_policy",
            "packaging",
            "Expected Linux non-release statement not found",
            "apps/desktop/packaging/README.md",
        ));
    }
}

fn check_lifecycle_and_update_oracles(root: &Path, checks: &mut Vec<CheckResult>) {
    let cases = [
        (
            "lifecycle.host_protocol_v5",
            "apps/desktop/src/host-protocol.ts",
            "DESKTOP_HOST_PROTOCOL_VERSION = 5",
            "Host control protocol version 5 verified",
        ),
        (
            "lifecycle.quit_inspection_deadline",
            "apps/desktop/src/host-process.ts",
            "QUIT_INSPECTION_DEADLINE_MS = 2_000",
            "Quit inspection deadline 2000ms verified",
        ),
        (
            "lifecycle.fatal_crash_report_wait",
            "apps/desktop/src/fatal-recovery.ts",
            "CRASH_REPORT_WAIT_MS = 1_000",
            "Fatal crash report wait 1000ms verified",
        ),
        (
            "lifecycle.login_shell_timeout",
            "apps/desktop/src/login-shell-environment.ts",
            "'DSH_DESKTOP_LOGIN_SHELL_TIMEOUT_MS', 10_000",
            "POSIX login-shell env probe timeout 10000ms verified",
        ),
        (
            "updates.fullscreen_exit_timeout",
            "apps/desktop/src/update-window.ts",
            "FULLSCREEN_EXIT_TIMEOUT_MS = 5000",
            "macOS update fullscreen exit timeout 5000ms verified",
        ),
        (
            "updates.schedule_defaults",
            "apps/desktop/src/update-schedule.ts",
            "'DSH_DESKTOP_UPDATE_CHECK_INTERVAL_MS', 600_000",
            "Update check schedule default 10m verified",
        ),
        (
            "deeplink.single_instance_lock",
            "apps/desktop/src/single-instance.ts",
            "requestSingleInstanceLock()",
            "Single-instance lock primitive verified in TS oracle",
        ),
    ];

    for (id, rel, needle, summary) in cases {
        match read_file(root, rel) {
            Ok(content) if content.contains(needle) => {
                checks.push(pass(id, "lifecycle-updates", summary, rel));
            }
            Ok(_) => checks.push(fail(
                id,
                "lifecycle-updates",
                format!("Expected token `{needle}` not found"),
                rel,
            )),
            Err(e) => checks.push(fail(id, "lifecycle-updates", e, rel)),
        }
    }
}

fn probe_rust_shell_parity_gaps(root: &Path, checks: &mut Vec<CheckResult>) {
    let rs_main = read_file(root, "rust/apps/dsh-gpui/src/main.rs").unwrap_or_default();
    let rs_window = read_file(root, "rust/crates/ui-prelude/src/window.rs").unwrap_or_default();
    let rs_assets = read_file(root, "rust/crates/ui-prelude/src/assets.rs").unwrap_or_default();

    let probes: Vec<(&str, &str, bool, &str, &str)> = vec![
        (
            "parity.main_window_starts_hidden",
            "window-chrome",
            !rs_window.contains("show: true"),
            "Main window must start hidden (show: false) until openInitialWindow selects Welcome vs Workspace",
            "rust/crates/ui-prelude/src/window.rs",
        ),
        (
            "parity.welcome_window_600x700",
            "window-chrome",
            rs_window.contains("welcome_window_options"),
            "Fixed 600x700 Welcome window (macOS menu vibrancy / Windows acrylic) not implemented",
            "rust/crates/ui-prelude/src/window.rs",
        ),
        (
            "parity.configurable_app_id",
            "packaging",
            !rs_window.contains("Some(\"ai.deepseek.harness\".into())"),
            "app_id is hardcoded to ai.deepseek.harness instead of DSH_DESKTOP_APP_ID",
            "rust/crates/ui-prelude/src/window.rs",
        ),
        (
            "parity.single_instance_lock",
            "single-instance",
            rs_main.contains("single_instance"),
            "Single-instance lock + second-instance focus/argv forwarding not wired in dsh-gpui",
            "rust/apps/dsh-gpui/src/main.rs",
        ),
        (
            "parity.deep_link_dsh_open",
            "deep-links",
            rs_main.contains("on_open_urls") && rs_main.contains("dsh://open"),
            "dsh://open deep-link handler and on_reopen activation not wired in dsh-gpui",
            "rust/apps/dsh-gpui/src/main.rs",
        ),
        (
            "parity.cancellable_quit_and_close_hide",
            "lifecycle",
            rs_main.contains("on_window_should_close")
                && !rs_main.contains("cx.on_action(|_: &Quit, cx| cx.quit())"),
            "Close-hides-window, task-aware quit confirmation, and Host teardown not wired in dsh-gpui",
            "rust/apps/dsh-gpui/src/main.rs",
        ),
        (
            "parity.windows_tray_and_background_notice",
            "tray",
            rs_main.contains("tray") && rs_main.contains("background_notice"),
            "Windows system tray (tray-windows.ico) and one-time background-close notice not implemented",
            "rust/apps/dsh-gpui/src/main.rs",
        ),
        (
            "parity.native_updater_and_mandatory_policy",
            "updates",
            rs_main.contains("update_coordinator") || rs_main.contains("UpdateCoordinator"),
            "Native updater, settings.json channel override, and mandatory update policy not implemented",
            "rust/apps/dsh-gpui/src/main.rs",
        ),
        (
            "parity.brand_fonts_ttf_otf",
            "assets",
            !rs_assets.contains(".woff2"),
            "BRAND_FONTS embeds raw .woff2 bytes into TextSystem::add_fonts (native font loaders require TTF/OTF)",
            "rust/crates/ui-prelude/src/assets.rs",
        ),
    ];

    for (id, category, implemented, message, evidence) in probes {
        if implemented {
            checks.push(pass(
                id,
                category,
                format!("Implemented: {message}"),
                evidence,
            ));
        } else {
            checks.push(gap(id, category, message, evidence));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oracle_invariants_all_pass() {
        let root = discover_repo_root();
        let report = run_validation(&root);
        let failures: Vec<&CheckResult> = report
            .checks
            .iter()
            .filter(|c| c.status == CheckStatus::Fail)
            .collect();
        assert!(
            failures.is_empty(),
            "Oracle invariant failures: {failures:#?}"
        );
        assert!(report.passed_count() >= 15);
    }

    #[test]
    fn report_serializes_valid_json_envelope() {
        let root = discover_repo_root();
        let report = run_validation(&root);
        let json = report.to_json();
        assert!(json.starts_with("{\n"));
        assert!(json.contains("\"open_gaps\":"));
        assert!(json.contains("\"checks\": ["));
    }
}
