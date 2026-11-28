//! Native shell boundaries: external sign-in, Platform page ownership and modality.

use std::{cell::RefCell, rc::Rc};

use dsh_prelude::anyhow::Result;
use dsh_ui_prelude::{
    Appearance, Locale,
    gpui::{self, img},
};

use super::{AccountView, SignInAttemptId, SignInPhase, links::authorize_url_with_theme};

/// An authorization window owned by the shell until login succeeds. On a
/// desktop with Host-managed external sign-in, this compatibility path is unused.
pub trait LoginWindow {
    fn closed(&self) -> bool;
    fn replace_location(&mut self, url: &str);
    fn close(self: Box<Self>);
    fn relinquish(self: Box<Self>);
}

#[derive(Default)]
pub struct BrowserLogin {
    popup: Option<Box<dyn LoginWindow>>,
    navigated: bool,
    attempt: Option<SignInAttemptId>,
}

impl BrowserLogin {
    /// Run on the initiating click before the asynchronous Host start request.
    /// The shell's preopened window, if any, starts blank with no opener.
    pub fn begin(&mut self, preopen: impl FnOnce() -> Option<Box<dyn LoginWindow>>) {
        self.dispose();
        self.popup = preopen();
    }

    /// Bind the reply to the window, then reconcile stream frames that arrived
    /// before the RPC resolved. Failed start closes the unused window.
    pub fn follow(
        &mut self,
        reply: Result<AccountView>,
        latest: Option<&AccountView>,
        appearance: Appearance,
    ) -> Result<()> {
        let result = reply.and_then(|view| {
            self.attempt = view.attempt.as_ref().map(|attempt| attempt.id.clone());
            self.update(Some(&view), appearance)?;
            self.update(latest, appearance)
        });
        if result.is_err() {
            self.dispose();
        }
        result
    }

    pub fn update(&mut self, view: Option<&AccountView>, appearance: Appearance) -> Result<()> {
        let Some(attempt) = view.and_then(|view| view.attempt.as_ref()) else {
            return Ok(());
        };
        if Some(&attempt.id) != self.attempt.as_ref() {
            return Ok(());
        }
        match attempt.phase {
            SignInPhase::Failed | SignInPhase::Expired | SignInPhase::Cancelled => self.dispose(),
            SignInPhase::Succeeded => {
                if let Some(popup) = self.popup.take() {
                    if self.navigated {
                        popup.relinquish();
                    } else {
                        popup.close();
                    }
                }
                self.attempt = None;
            }
            _ if !self.navigated => {
                if let Some(url) = &attempt.authorize_url {
                    self.navigated = true;
                    if let Some(popup) = self.popup.as_mut().filter(|popup| !popup.closed()) {
                        popup.replace_location(&authorize_url_with_theme(url, appearance)?);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn dispose(&mut self) {
        if let Some(popup) = self.popup.take() {
            popup.close();
        }
        self.attempt = None;
        self.navigated = false;
    }
}

impl Drop for BrowserLogin {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformPage {
    Usage,
    TopUp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformPageExit {
    Returned,
    Superseded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlatformPageClaim {
    pub page: PlatformPage,
    identity: u64,
}

type Close = Box<dyn FnOnce(PlatformPageExit)>;

#[derive(Default)]
struct PageState {
    serial: u64,
    current: Option<(PlatformPageClaim, Close)>,
}

/// Shared channel for Settings, the quota notice and onboarding. Publish the
/// new owner before notifying a previous owner, allowing stale releases safely.
#[derive(Default)]
pub struct PlatformPages {
    state: Rc<RefCell<PageState>>,
}

impl PlatformPages {
    pub fn snapshot(&self) -> Option<PlatformPageClaim> {
        self.state
            .borrow()
            .current
            .as_ref()
            .map(|(claim, _)| *claim)
    }

    pub fn open(
        &self,
        page: PlatformPage,
        publish: impl FnOnce(),
        on_close: impl FnOnce(PlatformPageExit) + 'static,
    ) -> PlatformPageLease {
        let (claim, retired) = {
            let mut state = self.state.borrow_mut();
            state.serial += 1;
            let claim = PlatformPageClaim {
                page,
                identity: state.serial,
            };
            let retired = state.current.replace((claim, Box::new(on_close)));
            (claim, retired)
        };
        publish();
        if let Some((_, on_close)) = retired {
            on_close(PlatformPageExit::Superseded);
        }
        PlatformPageLease {
            state: Rc::downgrade(&self.state),
            claim,
        }
    }

    pub fn close(&self, publish: impl FnOnce()) {
        let retired = self.state.borrow_mut().current.take();
        if let Some((_, on_close)) = retired {
            publish();
            on_close(PlatformPageExit::Returned);
        }
    }

    pub fn dispose(&self, publish: impl FnOnce()) {
        let retired = self.state.borrow_mut().current.take();
        if retired.is_some() {
            publish();
        }
    }
}

pub struct PlatformPageLease {
    state: std::rc::Weak<RefCell<PageState>>,
    claim: PlatformPageClaim,
}

impl PlatformPageLease {
    /// Unmount without claiming the viewer returned from the Platform.
    pub fn release(self, publish: impl FnOnce()) {
        let Some(state) = self.state.upgrade() else {
            return;
        };
        let retired = {
            let mut state = state.borrow_mut();
            if state
                .current
                .as_ref()
                .is_some_and(|(claim, _)| *claim == self.claim)
            {
                state.current.take()
            } else {
                None
            }
        };
        if retired.is_some() {
            publish();
        }
    }
}

/// The GPUI shell consults this state when dispatching keyboard or pointer
/// events to the covered background, including its caption-menu controls.
#[derive(Clone)]
pub struct OverlayInert(Rc<RefCell<InertState>>);

struct InertState {
    depth: usize,
    inert: bool,
    prior: bool,
}

impl OverlayInert {
    pub fn new(inert: bool) -> Self {
        Self(Rc::new(RefCell::new(InertState {
            depth: 0,
            inert,
            prior: inert,
        })))
    }

    pub fn is_inert(&self) -> bool {
        self.0.borrow().inert
    }

    pub fn acquire(&self) -> InertLease {
        let mut state = self.0.borrow_mut();
        if state.depth == 0 {
            state.prior = state.inert;
        }
        state.depth += 1;
        state.inert = true;
        InertLease(self.clone())
    }
}

pub struct InertLease(OverlayInert);

impl Drop for InertLease {
    fn drop(&mut self) {
        let mut state = self.0.0.borrow_mut();
        state.depth -= 1;
        if state.depth == 0 {
            state.inert = state.prior;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Illustration {
    Welcome,
    Recharge,
}

/// Select the same four variants of each complete Figma image, from DshAssets.
pub fn illustration_path(
    art: Illustration,
    locale: Locale,
    appearance: Appearance,
) -> &'static str {
    match (art, locale == Locale::Zh, appearance.is_dark()) {
        (Illustration::Welcome, false, false) => {
            "assets/ui-settings-account/onboarding-welcome.webp"
        }
        (Illustration::Welcome, false, true) => {
            "assets/ui-settings-account/onboarding-welcome-dark.webp"
        }
        (Illustration::Welcome, true, false) => {
            "assets/ui-settings-account/onboarding-welcome-zh.webp"
        }
        (Illustration::Welcome, true, true) => {
            "assets/ui-settings-account/onboarding-welcome-zh-dark.webp"
        }
        (Illustration::Recharge, false, false) => {
            "assets/ui-settings-account/onboarding-recharge.webp"
        }
        (Illustration::Recharge, false, true) => {
            "assets/ui-settings-account/onboarding-recharge-dark.webp"
        }
        (Illustration::Recharge, true, false) => {
            "assets/ui-settings-account/onboarding-recharge-zh.webp"
        }
        (Illustration::Recharge, true, true) => {
            "assets/ui-settings-account/onboarding-recharge-zh-dark.webp"
        }
    }
}

pub fn onboarding_illustration(
    art: Illustration,
    locale: Locale,
    appearance: Appearance,
) -> gpui::Img {
    img(gpui::SharedString::from(illustration_path(
        art, locale, appearance,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn superseded_lease_cannot_close_the_new_page() {
        let pages = PlatformPages::default();
        let exit = Rc::new(Cell::new(None));
        let previous = exit.clone();
        let first = pages.open(
            PlatformPage::Usage,
            || {},
            move |reason| previous.set(Some(reason)),
        );
        let next = exit.clone();
        let second = pages.open(
            PlatformPage::TopUp,
            || {},
            move |reason| next.set(Some(reason)),
        );
        assert_eq!(exit.get(), Some(PlatformPageExit::Superseded));
        first.release(|| panic!("stale release"));
        assert_eq!(pages.snapshot().unwrap().page, PlatformPage::TopUp);
        pages.close(|| {});
        assert_eq!(exit.get(), Some(PlatformPageExit::Returned));
        second.release(|| panic!("returned release"));
    }

    #[test]
    fn modality_restores_the_original_state_only_after_the_last_release() {
        let inert = OverlayInert::new(false);
        let a = inert.acquire();
        let b = inert.acquire();
        drop(a);
        assert!(inert.is_inert());
        drop(b);
        assert!(!inert.is_inert());
    }
}
