//! macOS provider-facing native preparation, permission-guide copy, capabilities,
//! and recent-window activity projection.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const AX_TRAVERSAL_MAX_ELEMENTS: u32 = 100_000;
pub const AX_TRAVERSAL_MAX_DEPTH: u32 = 512;
pub const PLATFORM_GUIDANCE: &str = "macOS: accessibility tree operations are available at app or window level. Simulated keyboard input is available at app level. Simulated mouse input is available at window level. pressKey, click, and drag accept command, control (or ctrl), option (or alt), shift, and fn. pressKey also accepts cmd for command. For pointer input on a sheet, select its window ID with app.getWindow(id). For menu items outside a window, use app.invoke(id). findApps searches /Applications, /System/Applications, and ~/Applications. Use the Computer Use permission page to grant the helper application Accessibility and Screen Recording permissions in System Settings. Native window and AX bounds use macOS points, while delivered screenshots carry their own pixel dimensions. show does not switch Spaces, and Stage Manager can present reduced window geometry; explain any required foreground step before calling app.activate() or performing an advertised AXRaise action.";
pub const CAPABILITY_METHODS: &[&str] = &[
    "getCapabilities",
    "listApps",
    "getApp",
    "activate",
    "show",
    "listWindows",
    "getState",
    "listActions",
    "getActionSchema",
    "performAction",
    "invoke",
    "mouseMove",
    "toggleMouse",
    "click",
    "setValue",
    "selectText",
    "typeText",
    "paste",
    "pressKey",
    "sendKeyEvent",
    "scroll",
    "drag",
    "screenshot",
    "getAccessibilityTree",
    "openPermissionSettings",
    "showPermissionGuide",
    "permissionStatus",
    "findApps",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MacPermission {
    Accessibility,
    ScreenRecording,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionCopy {
    pub instruction: String,
    pub back_label: String,
    pub finder_label: String,
    pub unavailable_message: String,
    pub settings_message: String,
    pub accessibility: String,
    pub screen_recording: String,
}

fn permission_copy(
    language: &str,
) -> (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
) {
    match language {
        "zh" => (
            "将 {application} 拖入上方列表以允许{permission}",
            "返回",
            "在 Finder 中显示",
            "找不到此应用。请重新启用 Computer Use 后重试",
            "请手动打开系统设置 > 隐私与安全性 > {permission}",
            "辅助功能",
            "屏幕录制",
        ),
        "ja" => (
            "{permission}を許可するには、{application}を上の一覧にドラッグしてください",
            "戻る",
            "Finder で表示",
            "アプリが見つかりません。Computer Use を再度有効にしてください。",
            "システム設定 > プライバシーとセキュリティ > {permission} を開いてください。",
            "アクセシビリティ",
            "画面収録",
        ),
        "es" => (
            "Arrastra {application} a la lista de arriba para permitir {permission}",
            "Volver",
            "Mostrar en Finder",
            "Aplicación no disponible. Vuelve a activar Computer Use e inténtalo de nuevo.",
            "Abre Configuración del sistema > Privacidad y seguridad > {permission}.",
            "Accesibilidad",
            "Grabación de pantalla",
        ),
        "fr" => (
            "Glissez {application} dans la liste ci-dessus pour autoriser {permission}",
            "Retour",
            "Afficher dans le Finder",
            "Application introuvable. Réactivez Computer Use et réessayez.",
            "Ouvrez Réglages Système > Confidentialité et sécurité > {permission}.",
            "Accessibilité",
            "Enregistrement d'écran",
        ),
        "de" => (
            "Ziehe {application} in die Liste oben, um {permission} zu erlauben",
            "Zurück",
            "Im Finder anzeigen",
            "Anwendung nicht verfügbar. Aktiviere Computer Use erneut.",
            "Öffne Systemeinstellungen > Datenschutz & Sicherheit > {permission}.",
            "Barrierefreiheit",
            "Bildschirmaufzeichnung",
        ),
        "ru" => (
            "Перетащите {application} в список выше, чтобы разрешить {permission}",
            "Назад",
            "Показать в Finder",
            "Приложение недоступно. Снова включите Computer Use и повторите попытку.",
            "Откройте Системные настройки > Конфиденциальность и безопасность > {permission}.",
            "Доступность",
            "Запись экрана",
        ),
        "pt" => (
            "Arraste {application} para a lista acima para permitir {permission}",
            "Voltar",
            "Mostrar no Finder",
            "Aplicativo indisponível. Ative Computer Use novamente e tente de novo.",
            "Abra Ajustes do Sistema > Privacidade e Segurança > {permission}.",
            "Acessibilidade",
            "Gravação de tela",
        ),
        _ => (
            "Drag {application} to the list above to allow {permission}",
            "Back",
            "Show in Finder",
            "Application unavailable. Enable Computer Use again and retry.",
            "Open System Settings > Privacy & Security > {permission} manually.",
            "Accessibility",
            "Screen Recording",
        ),
    }
}

/// Resolve native permission copy from the Client language; unsupported languages use English.
pub fn permission_parameters(
    method: &str,
    permission: MacPermission,
    locale: &str,
    poll_interval_ms: u64,
) -> Result<Vec<(String, String)>, String> {
    if !(100..=i32::MAX as u64).contains(&poll_interval_ms) {
        return Err("pollIntervalMs must be between 100 and 2147483647".into());
    }
    let language = locale
        .to_ascii_lowercase()
        .split('-')
        .next()
        .unwrap_or("en")
        .to_owned();
    let (instruction, back, finder, unavailable, settings, accessibility, recording) =
        permission_copy(&language);
    let permission_text = if permission == MacPermission::Accessibility {
        accessibility
    } else {
        recording
    };
    let settings_message = settings.replace("{permission}", permission_text);
    let mut fields = vec![
        ("permission".into(), permission_text.into()),
        ("settingsMessage".into(), settings_message),
    ];
    if method == "showPermissionGuide" {
        fields.extend([
            (
                "instruction".into(),
                instruction.replace("{permission}", permission_text),
            ),
            ("backLabel".into(), back.into()),
            ("finderLabel".into(), finder.into()),
            ("unavailableMessage".into(), unavailable.into()),
            ("pollIntervalMs".into(), poll_interval_ms.to_string()),
        ]);
    } else if method != "openPermissionSettings" {
        return Err(format!("unknown permission method {method}"));
    }
    Ok(fields)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowActivitySource {
    Agent,
    ExternalInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowActivityRow {
    pub window_id: String,
    pub source: WindowActivitySource,
    pub age_seconds: u64,
}

pub fn valid_window_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 10
        && value.chars().all(|c| c.is_ascii_digit())
        && !value.starts_with('0')
}

/// Render the exact system-reminder lines attached to a naturally scheduled step.
pub fn render_window_activity(rows: &[WindowActivityRow]) -> Option<String> {
    if rows.is_empty() {
        return None;
    }
    let mut lines = vec!["<system-reminder>".to_owned()];
    for row in rows {
        let actor = if row.source == WindowActivitySource::Agent {
            "another agent"
        } else {
            "a user or an automated program"
        };
        let elapsed = if row.age_seconds == 0 {
            "less than a second".into()
        } else {
            format!(
                "{} {}",
                row.age_seconds,
                if row.age_seconds == 1 {
                    "second"
                } else {
                    "seconds"
                }
            )
        };
        lines.push(format!(
            "Activity from {actor} was last detected on window {}, {elapsed} ago.",
            row.window_id
        ));
    }
    lines.extend([
        "Your actions may have been influenced.".into(),
        "</system-reminder>".into(),
    ]);
    Some(lines.join("\n"))
}

/// Architecture accepted for this host's prebuilt or source-built native helper.
pub fn native_host_architecture(platform: &str, arch: &str) -> Result<&'static str, String> {
    if platform != "darwin" {
        return Err("cua-macos requires macOS".into());
    }
    match arch {
        "arm64" => Ok("arm64"),
        "x64" => Ok("x64"),
        other => Err(format!("unsupported macOS architecture {other}")),
    }
}

/// Installed packages read the application from the sibling unpacked directory.
pub fn unpacked_package_root(package_root: &str) -> String {
    package_root.replacen("app.asar", "app.asar.unpacked", 1)
}
