//! Signed-in account notification queue and polling lifecycle.

use std::collections::BTreeSet;

pub mod composition;
pub mod config;
pub mod lifecycle;
pub mod locales;
mod view;

pub use composition::{
    CREDENTIAL_STORED, account_ui_changed, account_ui_refreshed, initial_account_snapshot,
    locale_changed, notice_interaction, notification_account_signed_in,
    notification_plugin_disposed,
};
pub use config::{AccountNotificationsConfig, ConfigError, apply_host, validate_config};
pub use lifecycle::{
    ABSENT_POLL_INTERVAL_MS, AccountNotification, AccountNotificationAction,
    AccountNotificationActionStyle, AccountNotificationBatch, AccountNotificationEvent,
    AccountNotificationId, AccountNotificationTarget, AccountRouteName, Clock, DiagnosticSink,
    MAX_POLL_INTERVAL_MS, NoticeStore, NoticeSubscription, NotificationAdapter, NotificationClient,
    NotificationLifecycle, NotificationRemote, StoreNotificationAdapter, apply_batch,
    create_notification_client, create_notification_client_with_diagnostics, expired,
    parse_timestamp_ms, stderr_diagnostic, system_time_ms,
};
pub use locales::{close_label, entries as locale_entries};
pub use view::{CardAction, CardCopy, Interaction, NoticeStack, Target};

pub struct Notice<C> {
    pub id: String,
    pub expires_at_ms: Option<i64>,
    pub copy: C,
}

impl<C> Notice<C> {
    fn live(&self, now_ms: i64) -> bool {
        self.expires_at_ms.is_none_or(|expiry| expiry > now_ms)
    }
}

#[derive(Clone)]
pub struct Poll {
    generation: u64,
    locale: String,
}

impl Poll {
    pub fn locale(&self) -> &str {
        &self.locale
    }
}

pub struct Batch<C> {
    pub notices: Vec<Notice<C>>,
    pub next_poll_ms: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ContentRead {
    pub locale: String,
    pub ids: Vec<String>,
    generation: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Displayed,
    CtaClicked,
    Dismissed,
}

pub struct Controller<C> {
    locale: String,
    active: bool,
    generation: u64,
    content_generation: u64,
    interval: Option<u64>,
    visible: Vec<Notice<C>>,
    shown: BTreeSet<String>,
}

impl<C: Clone> Controller<C> {
    pub fn new(locale: String) -> Self {
        Self {
            locale,
            active: false,
            generation: 0,
            content_generation: 0,
            interval: None,
            visible: Vec::new(),
            shown: BTreeSet::new(),
        }
    }

    pub fn start(&mut self) -> Poll {
        self.active = true;
        self.restart()
    }

    pub fn end(&mut self) {
        self.active = false;
        self.content_generation += 1;
        self.publish(Vec::new());
    }

    fn restart(&mut self) -> Poll {
        self.interval = None;
        self.next()
    }

    fn next(&mut self) -> Poll {
        self.generation += 1;
        Poll {
            generation: self.generation,
            locale: self.locale.clone(),
        }
    }

    pub fn refresh(&mut self) -> Option<Poll> {
        self.active.then(|| self.restart())
    }

    pub fn next_poll(&mut self, previous: &Poll) -> Option<Poll> {
        (self.active && previous.generation == self.generation).then(|| self.next())
    }

    pub fn notices(&self) -> &[Notice<C>] {
        &self.visible
    }

    /// Mirror the authoritative account lifecycle's active bit. Ending clears
    /// the same presentation state as the source controller; activating does
    /// not synthesize a network poll because the async lifecycle owns polling.
    pub fn set_active(&mut self, active: bool) {
        if active {
            self.active = true;
        } else {
            self.end();
        }
    }

    pub fn settle(
        &mut self,
        poll: &Poll,
        batch: Option<Batch<C>>,
        now: i64,
        default_ms: u64,
    ) -> Option<(u64, Option<ContentRead>)> {
        if !self.active || poll.generation != self.generation {
            return None;
        }
        let mut read = None;
        if let Some(Batch {
            mut notices,
            next_poll_ms,
        }) = batch
        {
            self.interval = Some(next_poll_ms);
            let stale_locale = poll.locale != self.locale;
            if stale_locale {
                for notice in &mut notices {
                    if let Some(old) = self.visible.iter().find(|old| old.id == notice.id) {
                        notice.copy = old.copy.clone();
                    }
                }
            }
            if let Some(front) = self
                .visible
                .first()
                .filter(|front| self.shown.contains(&front.id))
            {
                let front = notices
                    .iter()
                    .position(|item| item.id == front.id)
                    .map(|index| notices.remove(index))
                    .unwrap_or_else(|| Notice {
                        id: front.id.clone(),
                        expires_at_ms: front.expires_at_ms,
                        copy: front.copy.clone(),
                    });
                notices.insert(0, front);
            }
            notices.retain(|notice| notice.live(now));
            self.publish(notices);
            if stale_locale {
                read = self.read_content();
            }
        }
        Some((self.interval.unwrap_or(default_ms), read))
    }

    pub fn set_locale(&mut self, locale: String) -> Option<ContentRead> {
        if self.locale == locale {
            return None;
        }
        self.locale = locale;
        self.read_content()
    }

    fn read_content(&mut self) -> Option<ContentRead> {
        self.content_generation += 1;
        (self.active && !self.visible.is_empty()).then(|| ContentRead {
            generation: self.content_generation,
            locale: self.locale.clone(),
            ids: self
                .visible
                .iter()
                .map(|notice| notice.id.clone())
                .collect(),
        })
    }

    pub fn settle_content(
        &mut self,
        read: ContentRead,
        copy: impl IntoIterator<Item = (String, C)>,
    ) {
        if !self.active || read.generation != self.content_generation {
            return;
        }
        for (id, copy) in copy {
            if let Some(notice) = self.visible.iter_mut().find(|notice| notice.id == id) {
                notice.copy = copy;
            }
        }
    }

    fn publish(&mut self, notices: Vec<Notice<C>>) {
        self.shown
            .retain(|id| notices.iter().any(|notice| &notice.id == id));
        self.visible = notices;
    }

    /// Replace presentation content from the authoritative async lifecycle snapshot.
    /// This does not infer liveness or ordering here: the lifecycle owns both.
    pub fn replace_snapshot(&mut self, notices: Vec<Notice<C>>, now: i64) {
        let mut notices = notices;
        notices.retain(|notice| notice.live(now));
        self.publish(notices);
    }

    pub fn interact(&mut self, id: &str, event: Event, now: i64) -> Option<Event> {
        if !self.active {
            return None;
        }
        self.visible.retain(|notice| notice.live(now));
        self.shown
            .retain(|id| self.visible.iter().any(|notice| &notice.id == id));
        if self.visible.first()?.id != id {
            return None;
        }
        match event {
            Event::Displayed if !self.shown.insert(id.to_owned()) => return None,
            Event::Dismissed => {
                self.visible.remove(0);
                self.shown.remove(id);
            }
            _ => {}
        }
        Some(event)
    }
}

/// Project one authoritative account notification into the GPUI presentation model.
/// Non-localized metadata remains in `AccountNotification`; the card consumes only
/// the server-localized title, body, and actions plus the parsed display deadline.
pub fn presentation_notice(notice: &AccountNotification) -> Notice<CardCopy> {
    Notice {
        id: notice.id.to_string(),
        expires_at_ms: parse_timestamp_ms(&notice.display_until),
        copy: CardCopy {
            title: notice.title.clone().into(),
            body: notice.body.clone().into(),
            actions: notice
                .actions
                .iter()
                .map(|action| CardAction {
                    label: action.label.clone().into(),
                    primary: matches!(action.style, AccountNotificationActionStyle::Primary),
                    target: match action.target {
                        AccountNotificationTarget::AppRoute {
                            name: AccountRouteName::Account,
                        } => Target::Account,
                        AccountNotificationTarget::Dismiss => Target::Dismiss,
                    },
                })
                .collect(),
        },
    }
}

/// Project a front-to-back roster for `NoticeStack` without reordering or filtering.
pub fn presentation_notices(notices: &[AccountNotification]) -> Vec<Notice<CardCopy>> {
    notices.iter().map(presentation_notice).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(id: &str) -> Option<Batch<()>> {
        Some(Batch {
            notices: vec![Notice {
                id: id.into(),
                expires_at_ms: None,
                copy: (),
            }],
            next_poll_ms: 500,
        })
    }

    #[test]
    fn a_presented_foreground_card_stays_until_dismissed() {
        let mut controller = Controller::new("en".into());
        let poll = controller.start();
        assert_eq!(
            controller.settle(&poll, batch("first"), 0, 20),
            Some((500, None))
        );
        assert_eq!(
            controller.interact("first", Event::Displayed, 0),
            Some(Event::Displayed)
        );
        assert_eq!(controller.interact("first", Event::Displayed, 0), None);
        let next = controller.next_poll(&poll).unwrap();
        controller.settle(&next, batch("second"), 0, 20);
        assert_eq!(controller.notices()[0].id, "first");
        assert_eq!(
            controller.interact("first", Event::Dismissed, 0),
            Some(Event::Dismissed)
        );
        assert_eq!(controller.notices()[0].id, "second");
        controller.end();
        assert_eq!(controller.settle(&next, batch("first"), 0, 20), None);
        assert!(controller.notices().is_empty());
    }
}
