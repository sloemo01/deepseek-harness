//! Native Rust/GPUI migration of connector account registration, observation, and surfaces.

pub mod client;
pub mod locales;
pub mod presentation;
pub mod registry;
pub mod render;
pub mod state;
pub mod types;

pub use client::{
    ConnectorAccountController, ConnectorAccountFace, ConnectorAccountStreamEvent,
    ConnectorAccountStreamItem, ConnectorBundleAccountFace, ConnectorClientRuntime,
    ConnectorSurfaceRegistry, INJECT, apply, observe_connector_accounts_stream,
};
pub use presentation::{
    AccountCommandPort, AccountCommandState, BadgeTone, CommandRunOutcome, PluginsBadgeSubject,
    StateDotState, activation_auto_dismisses, activation_visible, badge_tone, failure_alert_text,
    run_account_command, state_dot_state,
};
pub use registry::{
    AccountViewProjection, ConnectorAccountError, ConnectorAccountRegistration,
    ConnectorAccountResult, ConnectorAccountSource, ConnectorAccounts, Present,
    RegistrationDisposer,
};
pub use state::{
    BrowserAccounts, ConnectorAccountNotice, ConnectorAccountsState, authorization_origin_allowed,
    authorization_page_allowed, parse_authorization_url,
};
pub use types::{
    ConnectorAccountButton, ConnectorAccountButtonVariant, ConnectorAccountCommand,
    ConnectorAccountConfirmation, ConnectorAccountCopy, ConnectorAccountDisplay,
    ConnectorAccountEntry, ConnectorAccountFailure, ConnectorAccountNote,
    ConnectorAccountOperation, ConnectorAccountOperationRef, ConnectorAccountPhase,
    ConnectorAccountResultRef, ConnectorAccountView, ConnectorAccountsView, ConnectorOperation,
    ConnectorOperationId, ConnectorOperationOutcome, ConnectorOperationResult, LocalizedText,
    OperationId,
};

use std::collections::{BTreeMap, BTreeSet};

pub struct Running<U> {
    pub id: OperationId,
    pub authorization: Option<U>,
}

pub struct Completed<C> {
    pub id: OperationId,
    pub notice: Option<C>,
}

pub struct Entry<U, C, D> {
    pub key: String,
    pub running: Option<Running<U>>,
    pub completed: Option<Completed<C>>,
    pub display: D,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Message<C> {
    ActionFailed,
    Succeeded(C),
}

struct Follow<U> {
    id: OperationId,
    opened: BTreeSet<U>,
}

pub struct Accounts<U, C, D> {
    linked: bool,
    disposed: bool,
    entries: BTreeMap<String, Entry<U, C, D>>,
    followed: BTreeMap<String, Follow<U>>,
    notice: Option<(u64, Message<C>)>,
    sequence: u64,
}

impl<U, C, D> Default for Accounts<U, C, D> {
    fn default() -> Self {
        Self {
            linked: true,
            disposed: false,
            entries: BTreeMap::new(),
            followed: BTreeMap::new(),
            notice: None,
            sequence: 0,
        }
    }
}

impl<U: Ord + Clone, C: Clone, D> Accounts<U, C, D> {
    pub fn linked(&self) -> bool {
        self.linked
    }
    pub fn entries(&self) -> &BTreeMap<String, Entry<U, C, D>> {
        &self.entries
    }
    pub fn notice(&self) -> Option<&(u64, Message<C>)> {
        self.notice.as_ref()
    }
    pub fn dismiss_notice(&mut self) {
        self.notice = None;
    }
    pub fn disconnected(&mut self) {
        self.linked = false;
    }
    pub fn dispose(&mut self) {
        self.disposed = true;
        self.followed.clear();
    }

    pub fn action_failed(&mut self) {
        if !self.disposed {
            self.notify(Message::ActionFailed);
        }
    }

    pub fn follow(&mut self, key: String, id: OperationId) -> Option<U> {
        if self.disposed {
            return None;
        }
        self.followed.insert(
            key.clone(),
            Follow {
                id,
                opened: BTreeSet::new(),
            },
        );
        self.track(&key)
    }

    pub fn update(&mut self, entries: Vec<Entry<U, C, D>>) -> Vec<U> {
        if self.disposed {
            return Vec::new();
        }
        let keys: Vec<_> = entries.iter().map(|entry| entry.key.clone()).collect();
        self.entries = entries
            .into_iter()
            .map(|entry| (entry.key.clone(), entry))
            .collect();
        self.followed
            .retain(|key, _| self.entries.contains_key(key));
        self.linked = true;
        keys.iter().filter_map(|key| self.track(key)).collect()
    }

    fn track(&mut self, key: &str) -> Option<U> {
        let entry = self.entries.get(key)?;
        let follow = self.followed.get_mut(key)?;
        let url = entry
            .running
            .as_ref()
            .filter(|running| running.id == follow.id)
            .and_then(|running| running.authorization.as_ref())
            .filter(|url| follow.opened.insert((*url).clone()))
            .cloned();
        if let Some(result) = entry
            .completed
            .as_ref()
            .filter(|result| result.id == follow.id)
        {
            let notice = result.notice.clone();
            self.followed.remove(key);
            if let Some(notice) = notice {
                self.notify(Message::Succeeded(notice));
            }
        }
        url
    }

    fn notify(&mut self, notice: Message<C>) {
        self.sequence += 1;
        self.notice = Some((self.sequence, notice));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_starting_surface_follows_each_page_once_and_notices_its_result() {
        let mut accounts = Accounts::default();
        let id = OperationId("op".into());
        let running = || Entry {
            key: "connector".into(),
            display: (),
            completed: None,
            running: Some(Running {
                id: id.clone(),
                authorization: Some("page"),
            }),
        };
        assert!(accounts.update(vec![running()]).is_empty());
        assert_eq!(
            accounts.follow("connector".into(), id.clone()),
            Some("page")
        );
        assert!(accounts.update(vec![running()]).is_empty());
        accounts.update(vec![Entry {
            key: "connector".into(),
            display: (),
            running: None,
            completed: Some(Completed {
                id: id.clone(),
                notice: Some("done"),
            }),
        }]);
        assert_eq!(accounts.notice(), Some(&(1, Message::Succeeded("done"))));
        accounts.dispose();
        assert!(accounts.follow("connector".into(), id).is_none());
    }

    #[test]
    fn plain_http_is_only_allowed_for_parsed_loopback_hosts() {
        assert!(authorization_origin_allowed("https", "example.org"));
        assert!(authorization_origin_allowed("http", "[::1]"));
        assert!(!authorization_origin_allowed(
            "http",
            "localhost.example.org"
        ));
        assert!(!authorization_origin_allowed("file", "localhost"));
    }
}
