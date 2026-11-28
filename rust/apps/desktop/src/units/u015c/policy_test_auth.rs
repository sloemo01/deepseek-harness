//! Isolated process-lifetime Feishu authentication policy for explicitly configured tests.
//!
//! GPUI does not expose Electron's isolated `Session` object. This module owns the security
//! decisions exactly; a native browser-window adapter must enforce them and provide cookie jar
//! isolation, permission denial, download denial, popup denial, and storage erasure.

use url::Url;

pub const LOGIN_LOADING_PAGE: &str = "renderer/policy-login-loading.html";
pub const LOGIN_LOADING_FILE: &str = "policy-login-loading.html";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopPolicyLoginResult {
    Returned,
    Cancelled,
    Failed,
}

impl DesktopPolicyLoginResult {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Returned => "returned",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopPolicyAuthPolicy {
    origin: Url,
    allowed_auth_origins: Vec<String>,
}

impl DesktopPolicyAuthPolicy {
    pub fn new(origin: &str, allowed_auth_origins: &[String]) -> Result<Self, String> {
        let origin =
            Url::parse(origin).map_err(|_| "desktop policy: invalid origin".to_string())?;
        if origin.scheme() != "https"
            || !origin.username().is_empty()
            || origin.password().is_some()
        {
            return Err("desktop policy: invalid origin".to_string());
        }
        Ok(Self {
            origin,
            allowed_auth_origins: allowed_auth_origins.to_vec(),
        })
    }

    pub fn origin(&self) -> &Url {
        &self.origin
    }

    /// Send only the configured policy request through the login session.
    pub fn authenticated_request_allowed(&self, value: &str) -> bool {
        let Ok(url) = Url::parse(value) else {
            return false;
        };
        url.origin().ascii_serialization() == self.origin.origin().ascii_serialization()
            && url.path() == "/api/v0/check_client_update"
            && url.username().is_empty()
            && url.password().is_none()
    }

    /// HTTPS navigation restricted to the policy and configured authentication origins.
    pub fn allowed_navigation(&self, value: &str) -> bool {
        let Ok(url) = Url::parse(value) else {
            return false;
        };
        let origin = url.origin().ascii_serialization();
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && (origin == self.origin.origin().ascii_serialization()
                || self
                    .allowed_auth_origins
                    .iter()
                    .any(|allowed| *allowed == origin))
    }

    /// Main/sub-frame document requests allow the owned placeholder or an allowed remote origin.
    pub fn document_request_cancelled(&self, value: &str) -> bool {
        !self.is_loading_document(value) && !self.allowed_navigation(value)
    }

    /// Recognize the owned placeholder document. Navigation events still require `allowed`.
    pub fn is_loading_document(&self, value: &str) -> bool {
        let Ok(url) = Url::parse(value) else {
            return false;
        };
        url.scheme() == "file" && url.path().ends_with(&format!("/{LOGIN_LOADING_FILE}"))
    }

    /// Navigation completion is not proof of authentication or valid policy; it only ends the flow.
    pub fn return_navigation(&self, value: &str) -> bool {
        let Ok(url) = Url::parse(value) else {
            return false;
        };
        url.origin().ascii_serialization() == self.origin.origin().ascii_serialization()
            && matches!(url.path(), "/" | "/feishu_auth_callback")
    }
}

/// Joining/cancellation state independent of the native window implementation.
#[derive(Debug, Default)]
pub struct PolicyLoginFlow {
    pending: bool,
    disposed: bool,
}

impl PolicyLoginFlow {
    /// Returns true when a new window must be opened; false means callers join/focus existing.
    pub fn begin(&mut self) -> Result<bool, DesktopPolicyLoginResult> {
        if self.disposed {
            return Err(DesktopPolicyLoginResult::Cancelled);
        }
        if self.pending {
            return Ok(false);
        }
        self.pending = true;
        Ok(true)
    }

    pub fn finish(
        &mut self,
        outcome: DesktopPolicyLoginResult,
    ) -> Option<DesktopPolicyLoginResult> {
        if !self.pending {
            return None;
        }
        self.pending = false;
        Some(outcome)
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
        self.pending = false;
    }

    pub fn is_pending(&self) -> bool {
        self.pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_only_https_configured_origins_without_credentials() {
        let policy = DesktopPolicyAuthPolicy::new(
            "https://policy.example.com",
            &["https://login.example.com".into()],
        )
        .unwrap();
        assert!(policy.allowed_navigation("https://policy.example.com/path"));
        assert!(policy.allowed_navigation("https://login.example.com/callback"));
        assert!(!policy.allowed_navigation("http://policy.example.com/"));
        assert!(!policy.allowed_navigation("https://user@policy.example.com/"));
        assert!(!policy.allowed_navigation("https://other.example.com/"));
    }

    #[test]
    fn policy_request_is_one_exact_path_at_policy_origin() {
        let policy = DesktopPolicyAuthPolicy::new("https://policy.example.com", &[]).unwrap();
        assert!(policy.authenticated_request_allowed(
            "https://policy.example.com/api/v0/check_client_update?x=1"
        ));
        assert!(!policy.authenticated_request_allowed("https://policy.example.com/other"));
        assert!(
            !policy.authenticated_request_allowed(
                "https://login.example.com/api/v0/check_client_update"
            )
        );
    }

    #[test]
    fn recognizes_loading_file_and_return_navigation() {
        let policy = DesktopPolicyAuthPolicy::new("https://policy.example.com", &[]).unwrap();
        assert!(
            policy.is_loading_document("file:///app/renderer/policy-login-loading.html?label=x")
        );
        assert!(policy.return_navigation("https://policy.example.com/"));
        assert!(policy.return_navigation("https://policy.example.com/feishu_auth_callback?code=x"));
        assert!(!policy.return_navigation("https://policy.example.com/other"));
    }
}
