//! GPUI account owner shared by Settings, sign-in, sidebar and notifications.

use std::{rc::Rc, sync::Arc};

use dsh_prelude::{
    anyhow::{Result, anyhow},
    futures::{FutureExt, future::Shared},
};
use dsh_ui_prelude::{
    ActiveTheme, Catalog,
    gpui::{Context, EventEmitter, Image, Task, http_client::Url},
};

use super::{
    AccountAvatar, AccountClientMetadata, AccountController, AccountSnapshot, AccountUpdate,
    AccountView, AvatarLoad, BalanceResult, Grant, ProfileResult, Refresh, RefreshRequest,
    SignInAttemptId,
    links::{ContactConfig, ContactContext, client_metadata, contact_url},
    platform::{BrowserLogin, LoginWindow},
};

/// Existing authenticated Host remotes. Refusals and transport failures remain
/// distinct at the adapter; individual account operations define presentation.
pub trait AccountTransport {
    fn get_profile(&self, client: AccountClientMetadata) -> Task<Result<Option<ProfileResult>>>;
    fn get_balance(&self, client: AccountClientMetadata) -> Task<Result<Option<BalanceResult>>>;
    fn start_sign_in(
        &self,
        client: AccountClientMetadata,
        origin: String,
        mode: ClientMode,
    ) -> Task<Result<AccountView>>;
    fn cancel_sign_in(&self, attempt: SignInAttemptId) -> Task<Result<()>>;
    fn has_running_account_tasks(&self) -> Task<Result<bool>>;
    fn sign_out(&self, client: AccountClientMetadata) -> Task<Result<()>>;
    fn initialize_default_model(&self) -> Task<Result<bool>>;
}

pub trait AccountShell {
    /// Decode one profile image without a Referer or credentials.
    fn load_avatar(&self, url: String) -> Task<Result<Arc<Image>>>;
    fn preopen_login(&self) -> Option<Box<dyn LoginWindow>>;
    /// None means this shell lacks a native device reader, not that it failed.
    fn device_info(&self) -> Option<Task<Result<String>>>;
    fn user_agent(&self) -> String;
}

pub trait AccountRefreshExtension {
    /// Run the signed-in extensions' explicit refresh fan-out in parallel.
    fn refresh(&self) -> Task<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientMode {
    Desktop,
    Web,
}

impl ClientMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Web => "web",
        }
    }
}

/// Observe ordinary snapshot publications with GPUI's entity observation.
/// This separate event matches the narrower account-ui/change contract.
pub struct AccountChanged {
    pub reset: bool,
}

pub type RefreshTask = Shared<Task<()>>;

pub struct AccountRuntime {
    state: AccountController,
    grant: Option<Grant>,
    remote: Rc<dyn AccountTransport>,
    shell: Rc<dyn AccountShell>,
    extensions: Option<Rc<dyn AccountRefreshExtension>>,
    version: Option<String>,
    mode: ClientMode,
    browser: BrowserLogin,
    refresh: Option<(Refresh, RefreshTask)>,
    avatar_task: Option<Task<()>>,
    image: Option<(AvatarLoad, Arc<Image>)>,
}

impl EventEmitter<AccountChanged> for AccountRuntime {}

impl AccountRuntime {
    pub fn new(
        remote: Rc<dyn AccountTransport>,
        shell: Rc<dyn AccountShell>,
        extensions: Option<Rc<dyn AccountRefreshExtension>>,
        mode: ClientMode,
        version: Option<String>,
    ) -> Self {
        Self {
            state: AccountController::new(mode == ClientMode::Desktop),
            grant: None,
            remote,
            shell,
            extensions,
            version,
            mode,
            browser: BrowserLogin::default(),
            refresh: None,
            avatar_task: None,
            image: None,
        }
    }

    pub fn snapshot(&self) -> &AccountSnapshot {
        self.state.snapshot()
    }
    pub fn section_visible(&self) -> bool {
        self.state.section_visible()
    }
    pub fn avatar(&self) -> Option<(AvatarLoad, &Arc<Image>)> {
        self.image
            .as_ref()
            .map(|(attempt, image)| (*attempt, image))
    }

    pub fn metadata(&self, locale: &str) -> Result<AccountClientMetadata> {
        client_metadata(locale, self.version.as_deref())
    }

    pub fn grant_access(&mut self) -> Grant {
        let grant = self.state.grant_access();
        self.grant = Some(grant);
        grant
    }

    pub fn revoke_access(&mut self, grant: Grant, cx: &mut Context<Self>) {
        if !self.state.revoke_access(grant) {
            return;
        }
        self.grant = None;
        self.refresh = None;
        self.clear_image();
        self.browser.dispose();
        cx.notify();
        cx.emit(AccountChanged { reset: true });
    }

    pub fn stream_failed(&mut self, grant: Grant, cx: &mut Context<Self>) {
        if self.state.stream_failed(grant) {
            cx.notify();
            cx.emit(AccountChanged { reset: true });
        }
    }

    pub fn receive_frame(
        &mut self,
        grant: Grant,
        generation: u64,
        update: AccountUpdate,
        accept: impl FnOnce(),
        cx: &mut Context<Self>,
    ) -> Result<bool> {
        let Some(effects) = self.state.receive_frame(grant, generation, update) else {
            return Ok(false);
        };
        self.refresh = None;
        self.clear_image();
        cx.notify();
        self.browser
            .update(self.state.snapshot().view.as_ref(), cx.theme().appearance)?;
        accept();
        cx.emit(AccountChanged {
            reset: effects.reset,
        });
        if effects.initialize_default_model {
            let request = self.remote.initialize_default_model();
            cx.spawn(async move |_, _| match request.await {
                Ok(true) => {}
                Ok(false) => dsh_prelude::tracing::error!(
                    reason = "refused",
                    "default model initialization failed"
                ),
                Err(_) => dsh_prelude::tracing::error!(
                    reason = "disconnected",
                    "default model initialization failed"
                ),
            })
            .detach();
        }
        self.refresh(cx);
        Ok(true)
    }

    /// Coalesce profile/wallet RPCs but publish each result as soon as it settles.
    pub fn refresh(&mut self, cx: &mut Context<Self>) -> Option<RefreshTask> {
        let token = match self.state.refresh() {
            RefreshRequest::Skip => return None,
            RefreshRequest::Join(_) => return self.refresh.as_ref().map(|(_, task)| task.clone()),
            RefreshRequest::Start(token) => token,
        };
        let metadata = self.metadata(cx.global::<Catalog>().locale().code());
        let profile = metadata
            .as_ref()
            .ok()
            .map(|metadata| self.remote.get_profile(metadata.clone()));
        let balance = metadata
            .as_ref()
            .ok()
            .map(|metadata| self.remote.get_balance(metadata.clone()));
        let task = cx
            .spawn(async move |entity, cx| {
                let mut profile_cx = cx.clone();
                let mut balance_cx = cx.clone();
                let profile = async {
                    let result = match profile {
                        Some(profile) => profile.await.unwrap_or(Some(ProfileResult::Failed)),
                        None => Some(ProfileResult::Failed),
                    };
                    if matches!(result, Some(ProfileResult::Failed)) {
                        dsh_prelude::tracing::error!(field = "profile", "account read failed");
                    }
                    let _ = entity.update(&mut profile_cx, |this, cx| {
                        if this.state.pending_refresh() != Some(token) || result.is_none() {
                            return;
                        }
                        let image = this.state.profile_result(token, result);
                        if this.state.snapshot().avatar.is_none() {
                            this.clear_image();
                        }
                        if let Some(image) = image {
                            this.load_image(image, cx);
                        }
                        cx.notify();
                    });
                };
                let balance = async {
                    let result = match balance {
                        Some(balance) => balance.await.unwrap_or(Some(BalanceResult::Failed)),
                        None => Some(BalanceResult::Failed),
                    };
                    if matches!(result, Some(BalanceResult::Failed)) {
                        dsh_prelude::tracing::error!(field = "balance", "account read failed");
                    }
                    let _ = entity.update(&mut balance_cx, |this, cx| {
                        if this.state.pending_refresh() != Some(token) || result.is_none() {
                            return;
                        }
                        this.state.balance_result(token, result);
                        cx.notify();
                    });
                };
                dsh_prelude::futures::join!(profile, balance);
                let _ = entity.update(cx, |this, _| {
                    this.state.finish_refresh(token);
                    if this
                        .refresh
                        .as_ref()
                        .is_some_and(|(active, _)| *active == token)
                    {
                        this.refresh = None;
                    }
                });
            })
            .shared();
        self.refresh = Some((token, task.clone()));
        Some(task)
    }

    pub fn refresh_account(&mut self, cx: &mut Context<Self>) -> Task<()> {
        if let Some(avatar) = self.state.retry_avatar() {
            self.load_image(avatar, cx);
            cx.notify();
        }
        let read = self.refresh(cx);
        let extensions = self
            .extensions
            .as_ref()
            .map(|extensions| extensions.refresh());
        cx.spawn(async move |_, _| {
            dsh_prelude::futures::join!(
                async {
                    if let Some(read) = read {
                        read.await;
                    }
                },
                async {
                    if let Some(extensions) = extensions {
                        extensions.await;
                    }
                },
            );
        })
    }

    /// Call only on viewer return from top-up; onboarding skips the extension fan-out.
    pub fn returned_from_top_up(&mut self, onboarding: bool, cx: &mut Context<Self>) -> Task<()> {
        let prior = self.refresh.as_ref().map(|(_, read)| read.clone());
        let grant = self.grant;
        cx.spawn(async move |entity, cx| {
            if let Some(prior) = prior {
                prior.await;
            }
            let _ = entity.update(cx, |this, cx| {
                if this.grant != grant {
                    return;
                }
                if onboarding {
                    this.refresh(cx);
                } else {
                    this.refresh_account(cx).detach();
                }
            });
        })
    }

    pub fn start_sign_in(
        &mut self,
        origin: &str,
        stream_base: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.state.start_login();
        cx.notify();
        let web = self.mode == ClientMode::Web;
        if web {
            self.browser.begin(|| self.shell.preopen_login());
        }
        let grant = self.grant;
        let request = (|| {
            let origin = if let Some(base) = stream_base.filter(|_| !web) {
                Url::parse(base)?.origin().ascii_serialization()
            } else {
                origin.to_owned()
            };
            Ok(self.remote.start_sign_in(
                self.metadata(cx.global::<Catalog>().locale().code())?,
                origin,
                self.mode,
            ))
        })();
        cx.spawn(async move |entity, cx| {
            let reply = match request {
                Ok(request) => request.await.map_err(|_| anyhow!("account start failed")),
                Err(error) => Err(error),
            };
            entity.update(cx, |this, cx| {
                if this.grant != grant {
                    return reply.map(|_| ());
                }
                let result = if web {
                    this.browser.follow(
                        reply,
                        this.state.snapshot().view.as_ref(),
                        cx.theme().appearance,
                    )
                } else {
                    reply.map(|_| ())
                };
                if result.is_err() {
                    this.state.login_failed();
                    cx.notify();
                }
                result
            })?
        })
    }

    pub fn cancel_sign_in(&self, attempt: SignInAttemptId) -> Task<Result<()>> {
        self.remote.cancel_sign_in(attempt)
    }

    pub fn has_running_account_tasks(&self) -> Task<Result<bool>> {
        self.remote.has_running_account_tasks()
    }

    pub fn sign_out(&self, cx: &Context<Self>) -> Task<Result<()>> {
        match self.metadata(cx.global::<Catalog>().locale().code()) {
            Ok(metadata) => self.remote.sign_out(metadata),
            Err(error) => Task::ready(Err(error)),
        }
    }

    pub fn contact_us(
        &self,
        config: ContactConfig,
        width: f64,
        height: f64,
        pixel_ratio: f64,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        let uid = match &self.state.snapshot().profile {
            Some(ProfileResult::Ready { value }) => value.id.as_ref().map(|id| id.0.clone()),
            _ => None,
        };
        let version = self.version.clone();
        let device = self.shell.device_info();
        let fallback = device.is_none().then(|| self.shell.user_agent());
        cx.spawn(async move |_, cx| {
            let device_info = match device {
                Some(read) => read.await.unwrap_or_default(),
                None => fallback.unwrap_or_default(),
            };
            let url = contact_url(
                &config,
                ContactContext {
                    uid: uid.as_deref(),
                    version: version.as_deref(),
                    device_info: &device_info,
                    width,
                    height,
                    pixel_ratio,
                },
            )?;
            cx.update(|app| app.open_url(&url))?;
            Ok(())
        })
    }

    pub fn show_login(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.state.show_login(visible);
        cx.notify();
    }

    pub fn set_onboarding(&mut self, active: bool, cx: &mut Context<Self>) {
        self.state.set_onboarding(active);
        cx.notify();
    }

    pub fn set_desktop_onboarding_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.state.snapshot().desktop_onboarding_visible != visible {
            self.state.set_desktop_onboarding_visible(visible);
            cx.notify();
        }
    }

    pub fn rendered_avatar_failed(&mut self, attempt: AvatarLoad, cx: &mut Context<Self>) {
        if self.state.rendered_avatar_failed(attempt) {
            self.clear_image();
            cx.notify();
        }
    }

    fn clear_image(&mut self) {
        self.avatar_task = None;
        self.image = None;
    }

    fn load_image(&mut self, avatar: AccountAvatar, cx: &mut Context<Self>) {
        self.clear_image();
        let request = self.shell.load_avatar(avatar.url);
        self.avatar_task = Some(cx.spawn(async move |entity, cx| {
            let image = request.await.ok();
            let _ = entity.update(cx, |this, cx| {
                if this.state.avatar_loaded(avatar.attempt, image.is_some()) {
                    this.image = image.map(|image| (avatar.attempt, image));
                    cx.notify();
                }
            });
        }));
    }
}
