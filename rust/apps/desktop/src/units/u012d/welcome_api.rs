//! Operations available to the isolated native welcome renderer.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Private native welcome channels, installed only while its window exists.
pub mod welcome_ipc {
    pub const SAVE_API_KEY: &str = "dsh-welcome:save-api-key";
    pub const ANALYTICS: &str = "dsh-welcome:analytics";
    pub const ANALYTICS_ENABLED: &str = "dsh-welcome:analytics-enabled";
    pub const SKIP: &str = "dsh-welcome:skip";
    pub const START: &str = "dsh-welcome:start";
    pub const CANCEL: &str = "dsh-welcome:cancel";
    pub const COPY_LINK: &str = "dsh-welcome:copy-link";
    pub const STATE: &str = "dsh-welcome:state";
    pub const TAKE_NOTICE: &str = "dsh-welcome:take-notice";
}

/// Credential writes return a safe outcome without exposing Host diagnostics.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum WelcomeSaveResult {
    Ok,
    Failed,
}

/// One-time notification retained by the main process until Welcome receives it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename = "session-expired", crate = "dsh_prelude::serde")]
pub enum WelcomeNotice {
    SessionExpired,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", crate = "dsh_prelude::serde")]
pub enum WelcomeEventName {
    AuthPageView,
    AuthPageClick,
    ApiKeySaveClick,
}

/// Authentication facts supplied at cold start or after a completed sign-out.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct WelcomeAuthentication {
    pub logged_in: bool,
    pub has_api_key: bool,
}

/// Decide whether startup or sign-out requires the welcome entry.
pub fn needs_welcome(authentication: WelcomeAuthentication) -> bool {
    !authentication.logged_in && !authentication.has_api_key
}

/// Host-owned operations used by the welcome window. Account and analytics types
/// are owned by other migration units and are represented by their wire JSON here.
pub trait WelcomeOperations {
    fn analytics(
        &self,
        event: WelcomeEventName,
        attributes: Value,
    ) -> impl Future<Output = Result<(), String>> + Send;
    fn analytics_enabled(&self) -> impl Future<Output = bool> + Send;
    fn take_notice(&self) -> impl Future<Output = Option<WelcomeNotice>> + Send;
    fn start_sign_in(&self) -> impl Future<Output = Result<Value, String>> + Send;
    fn cancel_sign_in(&self, id: &str) -> impl Future<Output = Result<Value, String>> + Send;
    fn copy_sign_in_link(&self, id: &str) -> impl Future<Output = Result<(), String>> + Send;
    fn save_api_key(&self, value: &str) -> impl Future<Output = WelcomeSaveResult> + Send;
    fn skip(&self) -> impl Future<Output = Result<(), String>> + Send;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_needed_only_without_both_routes() {
        assert!(needs_welcome(WelcomeAuthentication {
            logged_in: false,
            has_api_key: false
        }));
        assert!(!needs_welcome(WelcomeAuthentication {
            logged_in: true,
            has_api_key: false
        }));
        assert!(!needs_welcome(WelcomeAuthentication {
            logged_in: false,
            has_api_key: true
        }));
    }
}
