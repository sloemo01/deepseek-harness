//! Client-safe account state, native shell contracts and installation onboarding.

pub mod balance;
pub mod links;
pub mod locales;
pub mod onboarding;
pub mod platform;
pub mod runtime;

use dsh_prelude::serde::{Deserialize, Serialize};

pub const LOCALE_NAMESPACE: &str = "settings.account";
pub const ACCOUNT_WATCH: &str = "account/watch";
pub const CHANGE_EVENT: &str = "account-ui/change";
pub const REFRESH_EVENT: &str = "account-ui/refresh";
pub const NOTIFICATIONS_SLOT: &str = "settings.launcher.notifications";
pub const SECTION_ID: &str = "account";
pub const SECTION_ORDER: i32 = -10;
pub const PLATFORM_OVERLAY_ID: &str = "account.platform-page";
pub const ONBOARDING_OVERLAY_ID: &str = "desktop-onboarding";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AccountClientMetadata {
    pub version: String,
    pub locale: String,
    pub timezone_offset_seconds: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct SignInAttemptId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct AccountUserId(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum AccountStatus {
    SignedOut,
    CredentialStored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SignInPhase {
    Initializing,
    WaitingBrowser,
    Exchanging,
    Committing,
    Succeeded,
    Cancelled,
    Expired,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SignInErrorCode {
    NoResponse,
    Network,
    Protocol,
    Expired,
    Storage,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SignInAttempt {
    pub id: SignInAttemptId,
    pub phase: SignInPhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorize_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<SignInErrorCode>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AccountLinks {
    pub usage_url: String,
    pub top_up_url: String,
}

/// Client-safe Host projection; no token or unmasked contact data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct AccountView {
    pub status: AccountStatus,
    pub links: AccountLinks,
    pub attempt: Option<SignInAttempt>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "type", rename_all = "kebab-case")]
pub enum AccountUpdate {
    Snapshot { state: AccountView },
    CredentialsChanged { state: AccountView },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct AccountProfile {
    pub id: Option<AccountUserId>,
    pub name: Option<String>,
    pub contact: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "UPPERCASE")]
pub enum Currency {
    Cny,
    Usd,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct Wallet {
    pub currency: Currency,
    pub balance: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "status", rename_all = "lowercase")]
pub enum ProfileResult {
    Ready { value: AccountProfile },
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "status", rename_all = "lowercase")]
pub enum BalanceResult {
    Ready {
        value: Vec<Wallet>,
        #[serde(rename = "bonusWallets")]
        bonus_wallets: Vec<Wallet>,
    },
    Failed,
}

impl BalanceResult {
    /// Either a purchased or a granted wallet can fund the first onboarding step.
    pub fn has_credit(&self) -> bool {
        match self {
            Self::Ready {
                value,
                bonus_wallets,
            } => value
                .iter()
                .chain(bonus_wallets)
                .any(|wallet| balance::positive(&wallet.balance)),
            Self::Failed => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvatarStatus {
    Loading,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AvatarLoad(u64);

impl AvatarLoad {
    /// Rebuild the load identity carried by a renderer callback.
    pub fn from_generation(generation: u64) -> Self {
        Self(generation)
    }

    pub fn generation(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountAvatar {
    pub attempt: AvatarLoad,
    pub url: String,
    pub status: AvatarStatus,
}

/// Latest shared snapshot for both settings and the sidebar launcher.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountSnapshot {
    pub view: Option<AccountView>,
    pub failed: bool,
    pub profile: Option<ProfileResult>,
    pub balance: Option<BalanceResult>,
    pub avatar: Option<AccountAvatar>,
    pub login_visible: bool,
    pub login_failed: Option<bool>,
    pub onboarding: bool,
    pub desktop_onboarding_visible: bool,
}

impl AccountSnapshot {
    pub fn status(&self) -> Option<AccountStatus> {
        self.view.as_ref().map(|view| view.status)
    }

    pub fn signed_in(&self) -> bool {
        self.status() == Some(AccountStatus::CredentialStored)
    }

    pub fn notifications_active(&self) -> bool {
        self.signed_in() && !self.onboarding && !self.desktop_onboarding_visible
    }
}

/// The narrow snapshot projected as the account UI service.
#[derive(Clone, Copy, Debug)]
pub struct AccountUiState<'a> {
    pub view: Option<&'a AccountView>,
    pub failed: bool,
}

pub struct AccountNotificationsOwnerProps<F> {
    pub active: bool,
    pub open_account: F,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refresh(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshRequest {
    Skip,
    Join(Refresh),
    Start(Refresh),
}

/// Work to run after accepting a frame and publishing `account-ui/change`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameEffects {
    pub reset: bool,
    pub initialize_default_model: bool,
}

/// Own one instance per client feature; route mutations through a single UI thread.
/// Returned identities let the executor ignore asynchronous work from retired grants.
pub struct AccountController {
    snapshot: AccountSnapshot,
    serial: u64,
    grant: Option<Grant>,
    generation: u64,
    refresh: Option<Refresh>,
}

impl AccountController {
    pub fn new(desktop: bool) -> Self {
        Self {
            snapshot: AccountSnapshot {
                desktop_onboarding_visible: desktop,
                ..Default::default()
            },
            serial: 0,
            grant: None,
            generation: 0,
            refresh: None,
        }
    }

    pub fn snapshot(&self) -> &AccountSnapshot {
        &self.snapshot
    }

    pub fn ui_state(&self) -> AccountUiState<'_> {
        AccountUiState {
            view: self.snapshot.view.as_ref(),
            failed: self.snapshot.failed,
        }
    }

    pub fn grant_access(&mut self) -> Grant {
        if let Some(grant) = self.grant {
            return grant;
        }
        self.serial += 1;
        let grant = Grant(self.serial);
        self.grant = Some(grant);
        self.generation = 0;
        grant
    }

    pub fn has_access(&self) -> bool {
        self.grant.is_some()
    }

    pub fn section_visible(&self) -> bool {
        self.has_access() && self.snapshot.signed_in()
    }

    /// The shell publishes the clear/reset and disposes the stream, avatar and login window.
    pub fn revoke_access(&mut self, grant: Grant) -> bool {
        if self.grant != Some(grant) {
            return false;
        }
        self.grant = None;
        self.refresh = None;
        self.snapshot = AccountSnapshot {
            onboarding: self.snapshot.onboarding,
            desktop_onboarding_visible: self.snapshot.desktop_onboarding_visible,
            ..Default::default()
        };
        true
    }

    pub fn stream_failed(&mut self, grant: Grant) -> bool {
        if self.grant != Some(grant) {
            return false;
        }
        self.snapshot.failed = true;
        true
    }

    pub fn receive_frame(
        &mut self,
        grant: Grant,
        generation: u64,
        update: AccountUpdate,
    ) -> Option<FrameEffects> {
        if self.grant != Some(grant) {
            return None;
        }
        let (view, changed) = match update {
            AccountUpdate::Snapshot { state } => (state, false),
            AccountUpdate::CredentialsChanged { state } => (state, true),
        };
        let reset = changed
            || generation != self.generation
            || self.snapshot.status() != Some(view.status)
            || self.snapshot.failed;
        let succeeded = |view: &AccountView| {
            view.attempt
                .as_ref()
                .is_some_and(|attempt| attempt.phase == SignInPhase::Succeeded)
        };
        let initialize_default_model = view.status == AccountStatus::CredentialStored
            && succeeded(&view)
            && !self.snapshot.view.as_ref().is_some_and(succeeded);
        self.generation = generation;
        self.refresh = None;
        self.snapshot.view = Some(view);
        self.snapshot.failed = false;
        self.snapshot.profile = None;
        self.snapshot.balance = None;
        self.snapshot.avatar = None;
        Some(FrameEffects {
            reset,
            initialize_default_model,
        })
    }

    pub fn pending_refresh(&self) -> Option<Refresh> {
        self.refresh
    }

    pub fn refresh(&mut self) -> RefreshRequest {
        if !self.snapshot.signed_in() {
            return RefreshRequest::Skip;
        }
        if let Some(refresh) = self.refresh {
            return RefreshRequest::Join(refresh);
        }
        self.serial += 1;
        let refresh = Refresh(self.serial);
        self.refresh = Some(refresh);
        RefreshRequest::Start(refresh)
    }

    /// Apply a profile independently of the wallet result. Return the new
    /// no-referrer image request, if any; the shell detaches the old load.
    pub fn profile_result(
        &mut self,
        refresh: Refresh,
        result: Option<ProfileResult>,
    ) -> Option<AccountAvatar> {
        if self.refresh != Some(refresh) {
            return None;
        }
        let result = result?;
        let image = if let ProfileResult::Ready { value } = &result {
            self.set_avatar(value.avatar_url.as_deref())
        } else {
            None
        };
        self.snapshot.profile = Some(result);
        image
    }

    pub fn balance_result(&mut self, refresh: Refresh, result: Option<BalanceResult>) {
        if self.refresh == Some(refresh) && result.is_some() {
            self.snapshot.balance = result;
        }
    }

    pub fn finish_refresh(&mut self, refresh: Refresh) {
        if self.refresh == Some(refresh) {
            self.refresh = None;
        }
    }

    fn set_avatar(&mut self, url: Option<&str>) -> Option<AccountAvatar> {
        let url = url.filter(|url| !url.is_empty());
        if self
            .snapshot
            .avatar
            .as_ref()
            .map(|avatar| avatar.url.as_str())
            == url
        {
            return None;
        }
        self.snapshot.avatar = None;
        self.load_avatar(url?)
    }

    fn load_avatar(&mut self, url: &str) -> Option<AccountAvatar> {
        self.serial += 1;
        let next = AccountAvatar {
            attempt: AvatarLoad(self.serial),
            url: url.into(),
            status: AvatarStatus::Loading,
        };
        self.snapshot.avatar = Some(next.clone());
        Some(next)
    }

    pub fn retry_avatar(&mut self) -> Option<AccountAvatar> {
        let avatar = self.snapshot.avatar.as_ref()?;
        if avatar.status != AvatarStatus::Failed {
            return None;
        }
        self.load_avatar(&avatar.url.clone())
    }

    pub fn avatar_loaded(&mut self, attempt: AvatarLoad, success: bool) -> bool {
        let Some(avatar) = self.snapshot.avatar.as_mut() else {
            return false;
        };
        if avatar.attempt != attempt || avatar.status != AvatarStatus::Loading {
            return false;
        }
        avatar.status = if success {
            AvatarStatus::Ready
        } else {
            AvatarStatus::Failed
        };
        true
    }

    pub fn rendered_avatar_failed(&mut self, attempt: AvatarLoad) -> bool {
        let Some(avatar) = self.snapshot.avatar.as_mut() else {
            return false;
        };
        if avatar.attempt != attempt || avatar.status != AvatarStatus::Ready {
            return false;
        }
        avatar.status = AvatarStatus::Failed;
        true
    }

    pub fn show_login(&mut self, visible: bool) {
        self.snapshot.login_visible = visible;
    }
    pub fn start_login(&mut self) {
        self.show_login(true);
        self.snapshot.login_failed = Some(false);
    }
    pub fn login_failed(&mut self) {
        self.snapshot.login_failed = Some(true);
    }
    pub fn set_onboarding(&mut self, active: bool) {
        self.snapshot.onboarding = active;
    }
    pub fn set_desktop_onboarding_visible(&mut self, visible: bool) {
        self.snapshot.desktop_onboarding_visible = visible;
    }
}

/// Wait for any pre-return read (including failures), and then do a fresh read.
pub async fn refresh_after_return<P, F>(
    pending: Option<P>,
    refresh: impl FnOnce() -> F,
) -> F::Output
where
    P: Future,
    F: Future,
{
    if let Some(pending) = pending {
        let _ = pending.await;
    }
    refresh().await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> AccountView {
        AccountView {
            status: AccountStatus::CredentialStored,
            links: AccountLinks {
                usage_url: String::new(),
                top_up_url: String::new(),
            },
            attempt: None,
        }
    }

    #[test]
    fn revocation_drops_old_reads_frames_and_avatar_completions() {
        let mut account = AccountController::new(true);
        let grant = account.grant_access();
        assert!(
            account
                .receive_frame(grant, 1, AccountUpdate::Snapshot { state: view() })
                .unwrap()
                .reset
        );
        let RefreshRequest::Start(read) = account.refresh() else {
            panic!("start read");
        };
        assert_eq!(account.refresh(), RefreshRequest::Join(read));
        let image = account
            .set_avatar(Some("https://example.com/avatar"))
            .unwrap();
        assert!(account.revoke_access(grant));
        account.grant_access();
        assert!(
            account
                .receive_frame(grant, 2, AccountUpdate::Snapshot { state: view() })
                .is_none()
        );
        assert!(!account.avatar_loaded(image.attempt, true));
        account.balance_result(read, Some(BalanceResult::Failed));
        assert_eq!(account.snapshot().balance, None);
        assert!(!account.section_visible());
    }
}
