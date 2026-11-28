//! Native account settings, launcher, and shell overlay contributions.

mod account;
mod copy;
mod model;
mod onboarding;

pub use model::*;

use std::{collections::HashMap, time::Duration};

use dsh_ui_prelude::{
    ActiveTheme, Appearance, Locale,
    gpui::{self, App, Context, EventEmitter, FocusHandle, SharedString, Timer},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    Start,
    Cancel,
    CancelThenClose,
    CancelThenStart,
    CheckRunning,
    SignOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    Settings,
    Quota,
    Onboarding,
}

/// Result of bringing up the native Platform destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformStatus {
    Loading,
    Loaded,
    Failed,
}

#[derive(Clone, Copy, Debug)]
struct Claim {
    generation: u64,
    page: Page,
    owner: Owner,
    status: PlatformStatus,
    bounds: Option<gpui::Bounds<gpui::Pixels>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Confirmation {
    Credit,
    CreditSkip,
    Skip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layer {
    Platform(u64),
    Intro(Step),
    Confirmation(Confirmation),
    Login,
    SignOut,
    Quota,
}

/// Account contribution state. Retain one entity per shell, not per rendered slot.
pub struct AccountUi {
    snapshot: Snapshot,
    onboarding: Onboarding,
    last_visible: Option<Onboarding>,
    exit_generation: u64,
    reduced_motion: bool,
    native_platform: bool,
    locale: Locale,
    wide: bool,
    settings_open: bool,
    menu_open: bool,
    settings_shortcut: Option<SharedString>,
    pending: Option<(u64, Pending)>,
    serial: u64,
    failed: bool,
    sign_out_impact: Option<SignOutImpact>,
    copy_feedback: Option<&'static str>,
    copy_generation: u64,
    quota: Option<SharedString>,
    quota_generation: u64,
    holding_quota: bool,
    notice: Option<&'static str>,
    notice_serial: u64,
    claim: Option<Claim>,
    confirmation: Option<Confirmation>,
    handles: HashMap<&'static str, FocusHandle>,
    layer: Option<Layer>,
    previous_focus: Option<FocusHandle>,
    notifications: Option<Notices>,
}

impl EventEmitter<Command> for AccountUi {}

impl AccountUi {
    /// Construct a per-shell contribution. Set `native_platform` only when the
    /// desktop destination service is available.
    pub fn new(locale: Locale, native_platform: bool) -> Self {
        Self {
            snapshot: Snapshot::default(),
            onboarding: Onboarding::default(),
            last_visible: None,
            exit_generation: 0,
            reduced_motion: false,
            native_platform,
            locale,
            wide: true,
            settings_open: false,
            menu_open: false,
            settings_shortcut: None,
            pending: None,
            serial: 0,
            failed: false,
            sign_out_impact: None,
            copy_feedback: None,
            copy_generation: 0,
            quota: None,
            quota_generation: 0,
            holding_quota: false,
            notice: None,
            notice_serial: 0,
            claim: None,
            confirmation: None,
            handles: HashMap::new(),
            layer: None,
            previous_focus: None,
            notifications: None,
        }
    }

    pub fn signed_in(&self) -> bool {
        self.snapshot.signed_in()
    }

    pub fn profile(&self) -> Option<&Profile> {
        self.snapshot.profile()
    }

    pub fn set_shell(
        &mut self,
        locale: Locale,
        wide: bool,
        shortcut: Option<SharedString>,
        reduced_motion: bool,
        cx: &mut Context<Self>,
    ) {
        if self.locale == locale
            && self.wide == wide
            && self.settings_shortcut == shortcut
            && self.reduced_motion == reduced_motion
        {
            return;
        }
        self.locale = locale;
        self.wide = wide;
        self.settings_shortcut = shortcut;
        self.reduced_motion = reduced_motion;
        cx.notify();
    }

    pub fn set_settings_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.settings_open == open {
            return;
        }
        if open {
            cx.emit(Command::RefreshAccount);
        } else {
            self.release_owner(Owner::Settings, cx);
        }
        self.settings_open = open;
        cx.notify();
    }

    pub fn set_notifications(&mut self, renderer: Notices, cx: &mut Context<Self>) {
        self.notifications = Some(renderer);
        cx.notify();
    }

    pub fn open_account_settings(&self, cx: &mut Context<Self>) {
        cx.emit(Command::OpenSettings { account: true });
    }

    pub fn set_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        let previous = self.snapshot.attempt().map(|a| (&a.id, &a.authorize_url));
        let current = snapshot.attempt().map(|a| (&a.id, &a.authorize_url));
        if previous != current {
            self.copy_feedback = None;
            self.copy_generation = self.copy_generation.wrapping_add(1);
        }
        if self.snapshot.signed_in() && !snapshot.signed_in() {
            self.release_owner(Owner::Settings, cx);
            self.release_owner(Owner::Onboarding, cx);
            self.sign_out_impact = None;
            self.dismiss_quota(cx);
            if !self.onboarding.visible && self.last_visible.take().is_some() {
                cx.emit(Command::OnboardingVisible(false));
            }
        }
        if !self.snapshot.signed_in() && snapshot.signed_in() {
            if snapshot.model_onboarding {
                cx.emit(Command::CompleteModelOnboarding);
            }
            if snapshot.login_visible {
                cx.emit(Command::SetLoginVisible(false));
            }
        }
        self.snapshot = snapshot;
        self.update_quota_timer(cx);
        cx.notify();
    }

    /// Apply one Host account frame while preserving UI-owned login dialog state.
    /// A new stream generation resets detail reads and the avatar exactly like the
    /// browser account service; ordinary progress frames retain them.
    pub fn apply_remote_identity(
        &mut self,
        identity: Option<Identity>,
        stream_failed: bool,
        reset_details: bool,
        cx: &mut Context<Self>,
    ) {
        let previous_attempt = self
            .snapshot
            .attempt()
            .map(|a| (a.id.clone(), a.authorize_url.clone()));
        let signed_in_before = self.snapshot.signed_in();
        if reset_details {
            self.snapshot.profile = None;
            self.snapshot.balance = None;
            self.snapshot.avatar = None;
        }
        self.snapshot.identity = identity;
        self.snapshot.stream_failed = stream_failed;
        let current_attempt = self
            .snapshot
            .attempt()
            .map(|a| (a.id.clone(), a.authorize_url.clone()));
        if previous_attempt != current_attempt {
            self.copy_feedback = None;
            self.copy_generation = self.copy_generation.wrapping_add(1);
        }
        let signed_in = self.snapshot.signed_in();
        if signed_in_before && !signed_in {
            self.release_owner(Owner::Settings, cx);
            self.release_owner(Owner::Onboarding, cx);
            self.sign_out_impact = None;
            self.dismiss_quota(cx);
            if !self.onboarding.visible && self.last_visible.take().is_some() {
                cx.emit(Command::OnboardingVisible(false));
            }
        }
        if !signed_in_before && signed_in && self.snapshot.login_visible {
            self.snapshot.login_visible = false;
        }
        self.update_quota_timer(cx);
        cx.notify();
    }

    /// Mark the reconnecting account stream failed without discarding the last safe identity.
    pub fn mark_stream_failed(&mut self, cx: &mut Context<Self>) {
        self.snapshot.stream_failed = true;
        cx.notify();
    }

    /// Publish the profile half of a detail refresh and point the avatar at its
    /// safe image resource when the URL changes.
    pub fn apply_profile(&mut self, result: Query<Profile>, cx: &mut Context<Self>) {
        let avatar_url = match &result {
            Query::Ready(profile) => profile.avatar_url.clone(),
            Query::Failed => None,
        };
        if self
            .snapshot
            .profile()
            .and_then(|profile| profile.avatar_url.as_ref())
            != avatar_url.as_ref()
        {
            self.snapshot.avatar = avatar_url.map(|url| Avatar {
                generation: self.next_id(),
                image: url.as_ref().into(),
            });
        }
        self.snapshot.profile = Some(result);
        cx.notify();
    }

    /// Publish the wallet half of a detail refresh independently of profile.
    pub fn apply_balance(&mut self, result: Query<Balance>, cx: &mut Context<Self>) {
        self.snapshot.balance = Some(result);
        cx.notify();
    }

    /// Mark the user-visible login control failed when the start operation cannot even initiate.
    pub fn fail_sign_in(&mut self, cx: &mut Context<Self>) {
        self.failed = true;
        cx.notify();
    }

    /// Claim/release the model-credential sign-in slot for its mounted lifetime.
    pub fn set_model_onboarding(&mut self, active: bool, cx: &mut Context<Self>) {
        self.snapshot.model_onboarding = active;
        cx.emit(Command::SetModelOnboarding(active));
        if active && self.snapshot.signed_in() {
            cx.emit(Command::CompleteModelOnboarding);
        }
        cx.notify();
    }

    /// Update the host-owned Desktop introduction and retain the last page during
    /// durable completion and the exit interval.
    pub fn set_onboarding(&mut self, next: Onboarding, cx: &mut Context<Self>) {
        let before = self.onboarding_visible();
        if self.onboarding.visible != next.visible {
            cx.emit(Command::OnboardingWindowActive(next.visible));
        }
        let changed_page = next.step != self.onboarding.step || !self.onboarding.visible;
        let shown = next.visible
            && next.status != Status::Loading
            && (changed_page || self.onboarding.status == Status::Loading);
        if next.visible {
            self.last_visible = Some(next.clone());
        } else if next.step != Step::Done
            || !self.snapshot.signed_in()
            || self.reduced_motion && next.status == Status::Ready
        {
            self.last_visible = None;
        }
        if changed_page || !next.visible {
            self.confirmation = None;
        }
        if !next.visible {
            self.release_owner(Owner::Onboarding, cx);
        }
        let appeared_done = next.step == Step::Done
            && next.status == Status::Ready
            && (self.onboarding.step != Step::Done || self.onboarding.status != Status::Ready);
        self.onboarding = next;
        if shown {
            self.track_page("onboarding_page_view", None, cx);
        }
        if appeared_done && self.last_visible.is_some() {
            self.exit_generation = self.exit_generation.wrapping_add(1);
            let generation = self.exit_generation;
            cx.spawn(async move |view, cx| {
                Timer::after(Duration::from_millis(180)).await;
                let _ = view.update(cx, |ui, cx| {
                    if generation == ui.exit_generation
                        && !ui.onboarding.visible
                        && ui.onboarding.status == Status::Ready
                    {
                        ui.last_visible = None;
                        cx.emit(Command::OnboardingVisible(false));
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        let after = self.onboarding_visible();
        if before != after {
            cx.emit(Command::OnboardingVisible(after));
        }
        cx.notify();
    }

    pub fn onboarding_visible(&self) -> bool {
        self.onboarding.visible
            || self.last_visible.is_some()
            || self.onboarding.status == Status::Loading
    }

    /// Deliver an expiry or model sign-in notice. A repeated notice restarts the timer.
    pub fn notify_account(&mut self, expired: bool, cx: &mut Context<Self>) {
        let key = if expired {
            "sessionExpired"
        } else {
            "modelSignInRequired"
        };
        self.notice = Some(key);
        self.notice_serial = self.notice_serial.wrapping_add(1);
        let generation = self.notice_serial;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_secs(3)).await;
            let _ = view.update(cx, |ui, cx| {
                if ui.notice_serial == generation {
                    ui.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Present or withdraw the active account-routed quota notice.
    pub fn set_quota(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        if message.is_none() {
            self.release_owner(Owner::Quota, cx);
            self.release_quota(cx);
        }
        self.quota = message;
        self.update_quota_timer(cx);
        cx.notify();
    }

    fn update_quota_timer(&mut self, cx: &mut Context<Self>) {
        let show = self.quota.is_some() && self.quota_is_toast();
        if !show {
            self.quota_generation &= !1;
        } else if self.quota_generation & 1 == 0 {
            self.quota_generation = self.quota_generation.wrapping_add(3);
            let generation = self.quota_generation;
            cx.spawn(async move |view, cx| {
                Timer::after(Duration::from_secs(3)).await;
                let _ = view.update(cx, |ui, cx| {
                    if ui.quota_generation == generation {
                        ui.dismiss_quota(cx);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn quota_is_toast(&self) -> bool {
        !self.native_platform
            || !self.snapshot.signed_in()
                && (self.snapshot.identity.is_some() || self.snapshot.stream_failed)
    }

    /// Complete an account request. An old response cannot settle a newer request.
    /// Running uses `Ok(Some(impact))`; failure is treated as unknown.
    pub fn settle(
        &mut self,
        request: u64,
        result: Result<Option<SignOutImpact>, ()>,
        cx: &mut Context<Self>,
    ) {
        let Some((id, operation)) = self.pending else {
            return;
        };
        if id != request {
            return;
        }
        self.pending = None;
        match operation {
            Pending::CheckRunning => {
                self.menu_open = false;
                self.sign_out_impact =
                    Some(result.ok().flatten().unwrap_or(SignOutImpact::Unknown));
            }
            _ if result.is_err() => self.failed = true,
            Pending::CancelThenClose => self.close_login(cx),
            Pending::CancelThenStart => self.request(Pending::Start, cx),
            Pending::SignOut => self.sign_out_impact = None,
            _ => {}
        }
        cx.notify();
    }

    /// Deliver clipboard feedback for the attempt/URL pair that requested it.
    pub fn clipboard_result(
        &mut self,
        attempt: &str,
        url: &str,
        copied: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.snapshot.attempt().is_some_and(|a| {
            a.id.as_ref() == attempt && a.authorize_url.as_ref().is_some_and(|u| u.as_ref() == url)
        }) {
            return;
        }
        self.copy_feedback = Some(if copied { "copiedLink" } else { "copyFailed" });
        self.copy_generation = self.copy_generation.wrapping_add(1);
        let generation = self.copy_generation;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_secs(2)).await;
            let _ = view.update(cx, |ui, cx| {
                if ui.copy_generation == generation {
                    ui.copy_feedback = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Apply a native destination reply; retired requests cannot change the live overlay.
    pub fn platform_status(
        &mut self,
        generation: u64,
        status: PlatformStatus,
        cx: &mut Context<Self>,
    ) {
        if let Some(claim) = &mut self.claim
            && claim.generation == generation
        {
            claim.status = status;
            cx.notify();
        }
    }

    /// Call on shell teardown to release desktop and notice lifetimes.
    pub fn deactivate(&mut self, cx: &mut Context<Self>) {
        self.release_platform(cx);
        self.release_quota(cx);
        if self.onboarding.visible {
            cx.emit(Command::OnboardingWindowActive(false));
        }
        if self.onboarding_visible() {
            cx.emit(Command::OnboardingVisible(false));
        }
    }

    fn t(&self, key: &str) -> SharedString {
        copy::lookup(self.locale.code(), key)
            .or_else(|| copy::lookup("en", key))
            .unwrap_or_default()
            .into()
    }

    fn dark(cx: &App) -> bool {
        cx.theme().appearance == Appearance::Dark
    }

    fn next_id(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    fn focus_handle(&mut self, id: &'static str, cx: &mut Context<Self>) -> FocusHandle {
        self.handles
            .entry(id)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    fn request(&mut self, op: Pending, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let request = self.next_id();
        if op == Pending::Start {
            self.snapshot.login_visible = true;
            self.snapshot.login_failed = false;
        }
        let command = match op {
            Pending::Start => Command::Start { request },
            Pending::SignOut => Command::SignOut { request },
            Pending::CheckRunning => Command::CheckRunning { request },
            _ => {
                let Some(attempt) = self.snapshot.attempt() else {
                    return;
                };
                if !attempt.phase.active() || attempt.phase == Phase::Committing {
                    return;
                }
                Command::Cancel {
                    request,
                    attempt: attempt.id.clone(),
                }
            }
        };
        self.pending = Some((request, op));
        self.failed = false;
        cx.emit(command);
        cx.notify();
    }

    fn release_platform(&mut self, cx: &mut Context<Self>) -> Option<Claim> {
        let claim = self.claim.take()?;
        cx.emit(Command::ClosePlatform {
            generation: claim.generation,
        });
        Some(claim)
    }

    fn release_owner(&mut self, owner: Owner, cx: &mut Context<Self>) {
        if self.claim.is_some_and(|claim| claim.owner == owner) {
            self.release_platform(cx);
        }
    }

    fn view_platform(&mut self, page: Page, owner: Owner, cx: &mut Context<Self>) {
        if !self.native_platform {
            return;
        }
        let old = self.release_platform(cx);
        let generation = self.next_id();
        self.claim = Some(Claim {
            generation,
            page,
            owner,
            status: PlatformStatus::Loading,
            bounds: None,
        });
        cx.emit(Command::OpenPlatform { generation, page });
        if old.is_some_and(|claim| claim.owner == Owner::Quota) && owner != Owner::Quota {
            self.dismiss_quota(cx);
        }
        cx.notify();
    }

    fn return_platform(&mut self, cx: &mut Context<Self>) {
        if let Some(claim) = self.release_platform(cx) {
            if claim.owner == Owner::Quota {
                self.dismiss_quota(cx);
            }
            if claim.page == Page::TopUp {
                cx.emit(if claim.owner == Owner::Onboarding {
                    Command::RefreshDetails
                } else {
                    Command::RefreshAccount
                });
            }
        }
        cx.notify();
    }

    fn release_quota(&mut self, cx: &mut Context<Self>) {
        if self.holding_quota {
            self.holding_quota = false;
            cx.emit(Command::ReleaseQuota);
        }
    }

    fn dismiss_quota(&mut self, cx: &mut Context<Self>) {
        self.release_owner(Owner::Quota, cx);
        self.release_quota(cx);
        self.quota_generation &= !1;
        if self.quota.take().is_some() {
            cx.emit(Command::DismissQuota);
        }
    }

    fn track_page(
        &self,
        event: &'static str,
        button: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        if let Some(page) = self.onboarding.step.analytics_key() {
            let selected = match self.onboarding.step {
                Step::Purpose => self.onboarding.purpose.map(|choice| match choice {
                    Purpose::Office => "office",
                    Purpose::Development => "code",
                    Purpose::Both => "code_office",
                }),
                Step::Process => self.onboarding.process.map(|choice| match choice {
                    Process::Compact => "focus_result",
                    Process::Standard => "key_detail",
                    Process::Detailed => "full_process",
                }),
                _ => None,
            };
            cx.emit(Command::Track {
                event,
                page,
                button,
                selected: button.and(selected),
            });
        }
    }
}
