//! Desktop shell locale selection and cache-update decisions from `main.ts`.

use crate::units::u016b::{
    DesktopLocale, DesktopLocaleId, resolve_desktop_locale, resolve_desktop_startup_locale,
};

/// Owns the process-wide `windowsLanguage` override. The name is retained from
/// the oracle because Windows uses it for native caption/menu copy before the
/// Host-backed preference arrives.
#[derive(Clone, Debug)]
pub struct DesktopLocaleCoordinator {
    cached_language: Option<String>,
    locale: DesktopLocale,
}

impl DesktopLocaleCoordinator {
    /// Mirror startup: an absent cache uses ordered system languages; any cache
    /// value is resolved directly through the primary-subtag fallback path.
    pub fn startup(
        cached_language: Option<String>,
        _application_locale: &str,
        system_languages: &[impl AsRef<str>],
    ) -> Self {
        let locale = match cached_language.as_deref() {
            Some(cached) => resolve_desktop_locale(cached),
            None => resolve_desktop_startup_locale(None, system_languages),
        };
        let mut coordinator = Self {
            cached_language,
            locale,
        };
        coordinator.set_cached_id();
        coordinator
    }

    /// `currentDesktopLocale` before `main` assigns the startup selection. A
    /// missing cache is the only path that reads Electron's application locale.
    pub fn early_shell_locale(
        cached_language: Option<&str>,
        application_locale: &str,
    ) -> DesktopLocale {
        cached_language.map_or_else(
            || resolve_desktop_locale(application_locale),
            resolve_desktop_locale,
        )
    }

    /// Locale after startup initialization; by then `windowsLanguage` is the
    /// resolved shell id rather than Electron's raw application locale.
    pub fn current_for_shell(&self) -> DesktopLocale {
        self.locale
    }

    pub fn locale(&self) -> DesktopLocale {
        self.locale
    }

    pub fn cached_language(&self) -> Option<&str> {
        self.cached_language.as_deref()
    }

    fn set_cached_id(&mut self) {
        self.cached_language = Some(self.locale.id.as_str().to_string());
    }

    /// Apply the Host-backed startup preference and persist the resolved id.
    pub fn apply_host_preference(
        &mut self,
        preference: Option<&str>,
        system_languages: &[impl AsRef<str>],
    ) -> LocaleChange {
        self.locale = resolve_desktop_startup_locale(preference, system_languages);
        self.set_cached_id();
        LocaleChange {
            locale: self.locale,
            cache_write: Some(self.locale.id),
            changed: true,
            refresh_menu: true,
            notify_platform_view: false,
        }
    }

    /// Apply a product-rendered locale change. Cache persistence happens even
    /// when the resolved id is unchanged; menu and Platform notifications are
    /// emitted only for an actual dictionary change.
    pub fn apply_locale_changed(
        &mut self,
        next: &str,
        system_languages: &[impl AsRef<str>],
    ) -> LocaleChange {
        let current = resolve_desktop_startup_locale(Some(next), system_languages);
        let changed = current.id != self.locale.id;
        self.locale = current;
        self.set_cached_id();
        LocaleChange {
            locale: current,
            cache_write: Some(current.id),
            changed,
            refresh_menu: changed,
            notify_platform_view: changed,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LocaleChange {
    pub locale: DesktopLocale,
    pub cache_write: Option<DesktopLocaleId>,
    pub changed: bool,
    pub refresh_menu: bool,
    pub notify_platform_view: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_uses_cache_before_system_languages() {
        let coordinator =
            DesktopLocaleCoordinator::startup(Some("zh-CN".into()), "en-US", &["en-US", "ja-JP"]);
        assert_eq!(coordinator.locale().id, DesktopLocaleId::ZhCn);
        assert_eq!(coordinator.cached_language(), Some("zh-CN"));
        assert_eq!(coordinator.current_for_shell().id, DesktopLocaleId::ZhCn);

        let coordinator = DesktopLocaleCoordinator::startup(None, "fr-FR", &["ja-JP"]);
        assert_eq!(coordinator.locale().id, DesktopLocaleId::Ja);
        assert_eq!(coordinator.current_for_shell().id, DesktopLocaleId::Ja);
        assert_eq!(
            DesktopLocaleCoordinator::early_shell_locale(None, "fr-FR").id,
            DesktopLocaleId::Fr
        );
        assert_eq!(
            DesktopLocaleCoordinator::early_shell_locale(Some("zh-CN"), "fr-FR").id,
            DesktopLocaleId::ZhCn
        );
    }

    #[test]
    fn host_preference_and_renderer_changes_write_the_resolved_id() {
        let mut coordinator = DesktopLocaleCoordinator::startup(None, "en-US", &["en-US"]);
        coordinator.apply_host_preference(None, &["en-US"]);
        let change = coordinator.apply_locale_changed("zh", &["en-US"]);
        assert_eq!(change.locale.id, DesktopLocaleId::ZhCn);
        assert_eq!(change.cache_write, Some(DesktopLocaleId::ZhCn));
        assert!(change.changed);
        assert!(change.refresh_menu);
        assert!(change.notify_platform_view);
        assert_eq!(coordinator.cached_language(), Some("zh-CN"));

        let unchanged = coordinator.apply_locale_changed("zh", &["en-US"]);
        assert!(!unchanged.changed);
        assert!(!unchanged.refresh_menu);
        assert!(!unchanged.notify_platform_view);
        assert_eq!(unchanged.cache_write, Some(DesktopLocaleId::ZhCn));
    }
}
