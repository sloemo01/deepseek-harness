//! Platform-neutral state machines backing the former Electron preload scripts.
//!
//! Native GPUI does not expose Electron preload objects. These types preserve
//! the security validation, event fanout, deduplication, and lifecycle semantics;
//! render adapters wire them to windows and shell IPC.

use std::collections::HashSet;

use dsh_prelude::serde_json::Value;

use super::types::DesktopLocaleId;

/// Bootstrap facts accepted by platform-account preload validation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlatformAccountBootstrap {
    pub token: String,
    pub origin: String,
    pub locale: DesktopLocaleId,
}

/// Validate a synchronous platform bootstrap exactly at the trust boundary.
pub fn validate_platform_account_bootstrap(
    value: &Value,
    location_origin: &str,
) -> Option<PlatformAccountBootstrap> {
    let token = value.get("token")?.as_str()?;
    let origin = value.get("origin")?.as_str()?;
    let locale = value.get("locale")?.as_str()?;
    let locale = match locale {
        "en_US" => DesktopLocaleId::EnUs,
        "zh_CN" => DesktopLocaleId::ZhCn,
        _ => return None,
    };
    if token.is_empty() || origin != location_origin {
        return None;
    }
    Some(PlatformAccountBootstrap {
        token: token.to_string(),
        origin: origin.to_string(),
        locale,
    })
}

/// Cached token/locale plus locale subscriptions. Token getters never perform IPC.
pub struct PlatformAccountState {
    bootstrap: Option<PlatformAccountBootstrap>,
    listeners: HashSet<usize>,
    next_listener: usize,
}

impl PlatformAccountState {
    pub fn new(bootstrap: Option<PlatformAccountBootstrap>) -> Self {
        Self {
            bootstrap,
            listeners: HashSet::new(),
            next_listener: 0,
        }
    }

    pub fn auth_token(&self) -> Result<&str, &'static str> {
        self.bootstrap
            .as_ref()
            .map(|bootstrap| bootstrap.token.as_str())
            .ok_or("Platform initialization failed")
    }

    pub fn locale(&self) -> Result<DesktopLocaleId, &'static str> {
        self.bootstrap
            .as_ref()
            .map(|bootstrap| bootstrap.locale)
            .ok_or("Platform locale initialization failed")
    }

    /// Returns the listeners to notify when the value is a valid desktop locale.
    pub fn locale_changed(&mut self, value: &str) -> Option<Vec<usize>> {
        let locale = match value {
            "en_US" => DesktopLocaleId::EnUs,
            "zh_CN" => DesktopLocaleId::ZhCn,
            _ => return None,
        };
        let bootstrap = self.bootstrap.get_or_insert(PlatformAccountBootstrap {
            token: String::new(),
            origin: String::new(),
            locale,
        });
        bootstrap.locale = locale;
        Some(self.listeners.iter().copied().collect())
    }

    pub fn subscribe_locale(&mut self) -> usize {
        self.next_listener += 1;
        self.listeners.insert(self.next_listener);
        self.next_listener
    }

    pub fn unsubscribe_locale(&mut self, id: usize) {
        self.listeners.remove(&id);
    }
}

/// Theme source values deduplicated before notifying native theme.
#[derive(Default)]
pub struct NativeThemeSync {
    sent: Option<String>,
}

impl NativeThemeSync {
    /// Returns the value to send, or `None` when unchanged.
    pub fn attribute_changed(&mut self, value: Option<&str>) -> Option<String> {
        let value = value.map(str::to_string);
        if value == self.sent {
            None
        } else {
            self.sent = value.clone();
            value
        }
    }
}

/// Windows caption payload. The exact JSON array ordering is `[lang, color, symbolColor]`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowsAppearance {
    pub lang: String,
    pub color: String,
    pub symbol_color: String,
}

#[derive(Default)]
pub struct WindowsAppearanceSync {
    previous: Option<String>,
}

impl WindowsAppearanceSync {
    /// Deduplicate using the oracle's JSON-array representation.
    pub fn changed(&mut self, appearance: WindowsAppearance) -> Option<WindowsAppearance> {
        let current = dsh_prelude::serde_json::to_string(&dsh_prelude::serde_json::json!([
            appearance.lang,
            appearance.color,
            appearance.symbol_color
        ]))
        .unwrap_or_default();
        if self.previous.as_deref() == Some(current.as_str()) {
            None
        } else {
            self.previous = Some(current);
            Some(appearance)
        }
    }
}

/// Validate one mandatory-overlay action message before it reaches shell IPC.
pub fn validate_mandatory_action_message(value: &Value) -> Option<(u64, &str, &Value, &Value)> {
    if value.get("type")?.as_str()? != "dsh-mandatory-action" {
        return None;
    }
    let id = value.get("id")?.as_u64()?;
    let action = value.get("action")?.as_str()?;
    let version = value.get("version")?;
    let revision = value.get("revision")?;
    Some((id, action, version, revision))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn bootstrap_validation_rejects_origin_and_empty_token() {
        let value = json!({"token":"t","origin":"https://platform.example","locale":"en_US"});
        assert!(validate_platform_account_bootstrap(&value, "https://platform.example").is_some());
        assert!(validate_platform_account_bootstrap(&value, "https://evil.example").is_none());
        assert!(
            validate_platform_account_bootstrap(
                &json!({"token":"","origin":"https://platform.example","locale":"en_US"}),
                "https://platform.example"
            )
            .is_none()
        );
    }

    #[test]
    fn sync_helpers_deduplicate_exact_values() {
        let mut theme = NativeThemeSync::default();
        assert_eq!(theme.attribute_changed(Some("dark")), Some("dark".into()));
        assert_eq!(theme.attribute_changed(Some("dark")), None);
        let mut appearance = WindowsAppearanceSync::default();
        let value = WindowsAppearance {
            lang: "en".into(),
            color: "rgba(1, 2, 3, 1)".into(),
            symbol_color: "rgba(4, 5, 6, 1)".into(),
        };
        assert_eq!(appearance.changed(value.clone()), Some(value.clone()));
        assert_eq!(appearance.changed(value), None);
    }
}
