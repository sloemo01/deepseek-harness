//! Native welcome window configuration and operation validation.

use dsh_prelude::{
    anyhow::{Result, bail},
    async_trait,
    serde_json::Value,
};

use super::locale_facade::DesktopLocale;

/// Private native welcome channels, installed only while its window exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WelcomeIpc {
    pub save_api_key: &'static str,
    pub analytics: &'static str,
    pub analytics_enabled: &'static str,
    pub skip: &'static str,
    pub start: &'static str,
    pub cancel: &'static str,
    pub copy_link: &'static str,
    pub state: &'static str,
    pub take_notice: &'static str,
}

pub const WELCOME_IPC: WelcomeIpc = WelcomeIpc {
    save_api_key: "dsh-welcome:save-api-key",
    analytics: "dsh-welcome:analytics",
    analytics_enabled: "dsh-welcome:analytics-enabled",
    skip: "dsh-welcome:skip",
    start: "dsh-welcome:start",
    cancel: "dsh-welcome:cancel",
    copy_link: "dsh-welcome:copy-link",
    state: "dsh-welcome:state",
    take_notice: "dsh-welcome:take-notice",
};

/// Decide whether startup or sign-out requires the welcome entry.
pub fn needs_welcome(logged_in: bool, has_api_key: bool) -> bool {
    !logged_in && !has_api_key
}

#[derive(Clone, Debug, PartialEq)]
pub struct TitleBarOverlay {
    pub color: &'static str,
    pub symbol_color: &'static str,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WelcomeWindowOptions {
    pub width: u32,
    pub height: u32,
    pub use_content_size: bool,
    pub center: bool,
    pub resizable: bool,
    pub maximizable: bool,
    pub fullscreenable: bool,
    pub show: bool,
    pub title: String,
    pub background_color: &'static str,
    pub title_bar_hidden: bool,
    pub traffic_light_position: Option<(f64, f64)>,
    pub vibrancy: Option<&'static str>,
    pub visual_effect_state: Option<&'static str>,
    pub title_bar_overlay: Option<TitleBarOverlay>,
    pub background_material: Option<&'static str>,
    pub preload: String,
    pub additional_arguments: Vec<String>,
    /// Security invariants from the isolated renderer oracle. Native GPUI does
    /// not execute JavaScript, but the welcome surface retains the same least-capability contract.
    pub node_integration: bool,
    pub context_isolation: bool,
    pub sandbox: bool,
    pub web_security: bool,
}

/// Resolve the fixed-size welcome window's native material and controls.
pub fn welcome_window_options(platform: &str, locale: &DesktopLocale) -> WelcomeWindowOptions {
    let mac = platform == "macos" || platform == "darwin";
    let windows = platform == "windows" || platform == "win32";
    WelcomeWindowOptions {
        width: 600,
        height: 700,
        use_content_size: true,
        center: true,
        resizable: false,
        maximizable: false,
        fullscreenable: false,
        show: false,
        title: locale.messages.welcome_title.clone(),
        background_color: if mac || windows {
            "#00000000"
        } else {
            "#FFFFFF"
        },
        title_bar_hidden: mac || windows,
        traffic_light_position: mac.then_some((21.0, 21.0)),
        vibrancy: mac.then_some("menu"),
        visual_effect_state: mac.then_some("active"),
        title_bar_overlay: windows.then_some(TitleBarOverlay {
            color: "#00000000",
            symbol_color: "#0F1115",
            height: 42,
        }),
        background_material: windows.then_some("acrylic"),
        preload: "preload-welcome.cjs".into(),
        additional_arguments: vec![format!("--dsh-welcome-locale={}", locale.id)],
        node_integration: false,
        context_isolation: true,
        sandbox: true,
        web_security: true,
    }
}

/// Exact save result accepted by the presentation-only renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WelcomeApiKeySaveResult {
    pub ok: bool,
}

/// Host-owned operations used by the welcome surface.
#[async_trait]
pub trait WelcomeOperations: Send + Sync {
    async fn analytics(&self, event_name: &str, attributes: Value) -> Result<()>;
    async fn analytics_enabled(&self) -> Result<bool>;
    async fn take_notice(&self) -> Result<Option<String>>;
    async fn start_sign_in(&self) -> Result<Value>;
    async fn cancel_sign_in(&self, id: &str) -> Result<Value>;
    async fn copy_sign_in_link(&self, id: &str) -> Result<()>;
    async fn save_api_key(&self, value: &str) -> Result<WelcomeApiKeySaveResult>;
    async fn skip(&self) -> Result<()>;
}

/// Validate the exact analytics allowlist before invoking product analytics.
pub fn validate_welcome_analytics(event_name: &str, attributes: &Value) -> Result<Value> {
    let object = attributes.as_object().ok_or_else(|| {
        dsh_prelude::anyhow::anyhow!("desktop welcome: invalid analytics attributes")
    })?;
    if event_name == "auth_page_click"
        && object.len() == 1
        && matches!(
            object.get("button_name").and_then(Value::as_str),
            Some("sign_in" | "api-key")
        )
    {
        return Ok(attributes.clone());
    }
    if matches!(event_name, "auth_page_view" | "api_key_save_click") && object.is_empty() {
        return Ok(attributes.clone());
    }
    bail!("desktop welcome: invalid analytics event")
}

/// API keys accepted by the isolated welcome surface: printable non-space ASCII.
pub fn valid_welcome_api_key(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

pub fn validate_welcome_attempt_id(id: &str) -> Result<&str> {
    // The oracle validates only the IPC boundary type; Rust's `&str` already
    // carries that invariant, so every string attempt id reaches its owner.
    Ok(id)
}

/// Process-wide welcome IPC ownership. Registering a new window replaces the
/// previous handlers immediately, before the previous native window emits closed.
#[derive(Debug)]
pub struct WelcomeHandlerOwnership {
    active: std::sync::atomic::AtomicU64,
}

impl Default for WelcomeHandlerOwnership {
    fn default() -> Self {
        Self::new()
    }
}

impl WelcomeHandlerOwnership {
    pub fn new() -> Self {
        Self { active: 0.into() }
    }

    fn register(&self) -> u64 {
        self.active
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1
    }

    fn is_owner(&self, generation: u64) -> bool {
        self.active.load(std::sync::atomic::Ordering::SeqCst) == generation
    }
}

/// Native action router replacing Electron IPC handler ownership. Callers pass
/// the owning window/frame identities supplied by their window adapter; mismatches
/// fail with the exact unowned-frame error before operations are invoked.
pub struct WelcomeActionRouter {
    operations: std::sync::Arc<dyn WelcomeOperations>,
    owner_window: u64,
    owner_frame: u64,
    ownership: std::sync::Arc<WelcomeHandlerOwnership>,
    generation: u64,
    active: std::sync::atomic::AtomicBool,
}

impl WelcomeActionRouter {
    pub fn new(
        operations: std::sync::Arc<dyn WelcomeOperations>,
        owner_window: u64,
        owner_frame: u64,
        ownership: std::sync::Arc<WelcomeHandlerOwnership>,
    ) -> Self {
        let generation = ownership.register();
        Self {
            operations,
            owner_window,
            owner_frame,
            ownership,
            generation,
            active: true.into(),
        }
    }

    pub fn dispose(&self) {
        self.active
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    fn assert_sender(&self, window: u64, frame: u64) -> Result<()> {
        if !self.active.load(std::sync::atomic::Ordering::SeqCst)
            || !self.ownership.is_owner(self.generation)
            || window != self.owner_window
            || frame != self.owner_frame
        {
            bail!("desktop welcome: rejected action from an unowned frame");
        }
        Ok(())
    }

    pub async fn analytics_enabled(&self, window: u64, frame: u64) -> Result<bool> {
        self.assert_sender(window, frame)?;
        self.operations.analytics_enabled().await
    }

    pub async fn analytics(
        &self,
        window: u64,
        frame: u64,
        event_name: &str,
        attributes: Value,
    ) -> Result<()> {
        self.assert_sender(window, frame)?;
        let attributes = validate_welcome_analytics(event_name, &attributes)?;
        self.operations.analytics(event_name, attributes).await
    }

    pub async fn take_notice(&self, window: u64, frame: u64) -> Result<Option<String>> {
        self.assert_sender(window, frame)?;
        self.operations.take_notice().await
    }

    pub async fn save_api_key(
        &self,
        window: u64,
        frame: u64,
        value: &str,
    ) -> Result<WelcomeApiKeySaveResult> {
        self.assert_sender(window, frame)?;
        if !valid_welcome_api_key(value) {
            return Ok(WelcomeApiKeySaveResult { ok: false });
        }
        self.operations.save_api_key(value).await
    }

    pub async fn skip(&self, window: u64, frame: u64) -> Result<()> {
        self.assert_sender(window, frame)?;
        self.operations.skip().await
    }

    pub async fn start_sign_in(&self, window: u64, frame: u64) -> Result<Value> {
        self.assert_sender(window, frame)?;
        self.operations.start_sign_in().await
    }

    pub async fn cancel_sign_in(&self, window: u64, frame: u64, id: &str) -> Result<Value> {
        self.assert_sender(window, frame)?;
        self.operations
            .cancel_sign_in(validate_welcome_attempt_id(id)?)
            .await
    }

    pub async fn copy_sign_in_link(&self, window: u64, frame: u64, id: &str) -> Result<()> {
        self.assert_sender(window, frame)?;
        self.operations
            .copy_sign_in_link(validate_welcome_attempt_id(id)?)
            .await
    }
}

/// Native window adapter owned by the GPUI shell integration.
#[async_trait]
pub trait WelcomeNativeWindow: Send {
    async fn load_welcome_document(&self) -> Result<()>;
    fn show(&self);
    fn destroy(&self);
    fn is_destroyed(&self) -> bool;
    fn window_id(&self) -> u64;
    fn main_frame_id(&self) -> u64;
}

/// Window factory seam. The implementation must deny window-open requests and
/// prevent navigation, matching the oracle's renderer lockdown.
pub trait WelcomeWindowFactory: Send + Sync {
    fn create(&self, options: WelcomeWindowOptions) -> std::sync::Arc<dyn WelcomeNativeWindow>;
}

/// Window plus the currently owned native action router.
pub struct OpenedWelcomeWindow {
    pub window: std::sync::Arc<dyn WelcomeNativeWindow>,
    pub router: WelcomeActionRouter,
}

/// Open the process's sole welcome window. Handler ownership is replaced before
/// loading; a failed load destroys the window, and a superseded/destroyed window
/// is never shown. After a successful first paint request the host records the
/// exact `auth_page_view` analytics event without blocking window visibility.
pub async fn open_welcome_window(
    locale: &DesktopLocale,
    platform: &str,
    factory: &dyn WelcomeWindowFactory,
    operations: std::sync::Arc<dyn WelcomeOperations>,
    ownership: std::sync::Arc<WelcomeHandlerOwnership>,
) -> Result<OpenedWelcomeWindow> {
    let window = factory.create(welcome_window_options(platform, locale));
    let router = WelcomeActionRouter::new(
        operations,
        window.window_id(),
        window.main_frame_id(),
        ownership,
    );
    if let Err(error) = window.load_welcome_document().await {
        router.dispose();
        if !window.is_destroyed() {
            window.destroy();
        }
        return Err(error);
    }
    if router.ownership.is_owner(router.generation) && !window.is_destroyed() {
        window.show();
        let operations = std::sync::Arc::clone(&router.operations);
        dsh_prelude::tokio::spawn(async move {
            let _ = operations
                .analytics("auth_page_view", dsh_prelude::serde_json::json!({}))
                .await;
        });
    }
    Ok(OpenedWelcomeWindow { window, router })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_api_key_and_analytics() {
        assert!(valid_welcome_api_key("sk-test"));
        assert!(!valid_welcome_api_key("bad key"));
        assert!(
            validate_welcome_analytics(
                "auth_page_click",
                &dsh_prelude::serde_json::json!({"button_name":"api-key"})
            )
            .is_ok()
        );
        assert!(
            validate_welcome_analytics(
                "auth_page_click",
                &dsh_prelude::serde_json::json!({"button_name":"api-key","token":"private"})
            )
            .is_err()
        );
        assert!(
            validate_welcome_analytics("desktop_app_launch", &dsh_prelude::serde_json::json!({}))
                .is_err()
        );
    }
}
