//! Platform-neutral browser-side connector account state.

use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv6Addr;
use std::str::FromStr;

use dsh_prelude::serde::{Deserialize, Serialize};

use super::types::{ConnectorAccountEntry, ConnectorOperationId, LocalizedText};

/// A transient outcome the page reports outside its own lifetime; `seq` distinguishes repeats.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind")]
pub enum ConnectorAccountNotice {
    #[serde(rename = "succeeded")]
    Succeeded { seq: u64, text: LocalizedText },
    #[serde(rename = "action-failed")]
    ActionFailed { seq: u64 },
}

impl ConnectorAccountNotice {
    pub fn seq(&self) -> u64 {
        match self {
            Self::Succeeded { seq, .. } | Self::ActionFailed { seq } => *seq,
        }
    }
}

/// What this browser shows: the Host's accounts, stream state, and latest notice.
/// Account order is the Host publication order, matching JavaScript `Map` insertion order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectorAccountsState {
    pub accounts: Vec<ConnectorAccountEntry>,
    pub linked: bool,
    pub notice: Option<ConnectorAccountNotice>,
}

impl ConnectorAccountsState {
    pub fn account(&self, key: &str) -> Option<&ConnectorAccountEntry> {
        self.accounts.iter().find(|entry| entry.key == key)
    }

    pub fn account_for_package(&self, package_name: &str) -> Option<&ConnectorAccountEntry> {
        self.accounts
            .iter()
            .find(|entry| entry.package_name.as_deref() == Some(package_name))
    }
}

#[derive(Debug)]
struct FollowedOperation {
    id: ConnectorOperationId,
    opened: BTreeSet<String>,
}

/// The part of account operation following that is local to one browser/native shell.
///
/// The type does not own the network stream: the native adapter feeds each accepted Host view
/// through [`BrowserAccounts::show`] and opens returned authorization URLs with the OS opener.
/// That split keeps the ordering, de-duplication, notice, and disposal semantics testable without
/// a browser or a particular RPC transport.
#[derive(Debug, Default)]
pub struct BrowserAccounts {
    state: ConnectorAccountsState,
    followed: BTreeMap<String, FollowedOperation>,
    seq: u64,
    disposed: bool,
}

impl BrowserAccounts {
    pub fn new() -> Self {
        Self {
            state: ConnectorAccountsState {
                accounts: Vec::new(),
                linked: true,
                notice: None,
            },
            followed: BTreeMap::new(),
            seq: 0,
            disposed: false,
        }
    }

    pub fn state(&self) -> &ConnectorAccountsState {
        &self.state
    }

    pub fn is_disposed(&self) -> bool {
        self.disposed
    }

    /// Follow an operation this browser started, replacing the account's previous one.
    /// Returns a page that must open at once when the stream already delivered it.
    pub fn follow(&mut self, key: &str, id: ConnectorOperationId) -> Option<String> {
        if self.disposed {
            return None;
        }
        self.followed.insert(
            key.to_owned(),
            FollowedOperation {
                id,
                opened: BTreeSet::new(),
            },
        );
        self.track(key)
    }

    /// Report that a Host call this browser made did not finish.
    pub fn failed(&mut self) {
        self.notify_action_failed();
    }

    pub fn dismiss_notice(&mut self) {
        self.state.notice = None;
    }

    /// The carrier reports a recoverable loss; the next delivered item marks the stream linked again.
    pub fn carrier_failed(&mut self) {
        if !self.disposed {
            self.state.linked = false;
        }
    }

    /// A terminal stream failure leaves already published accounts visible but disables actions.
    pub fn stream_failed(&mut self) {
        if !self.disposed {
            self.state.linked = false;
        }
    }

    /// Stop following operations. Link state intentionally remains whatever it was: disposal is not
    /// a stream failure, and an item racing disposal must not mutate the page afterwards.
    pub fn dispose(&mut self) {
        self.disposed = true;
        self.followed.clear();
    }

    /// Publish one complete account set. Returned URLs are the newly seen authorization pages of
    /// operations started in this browser. Every exact page value is returned at most once.
    pub fn show(&mut self, entries: Vec<ConnectorAccountEntry>) -> Vec<String> {
        if self.disposed {
            return Vec::new();
        }
        let keys: Vec<String> = entries.iter().map(|entry| entry.key.clone()).collect();
        self.state.accounts = entries;
        self.followed
            .retain(|key, _| self.state.accounts.iter().any(|entry| entry.key == *key));
        self.state.linked = true;
        keys.into_iter()
            .filter_map(|key| self.track(&key))
            .collect()
    }

    fn track(&mut self, key: &str) -> Option<String> {
        let entry = self.state.accounts.iter().find(|entry| entry.key == key)?;
        let operation = entry.operation.clone();
        let result = entry.result.clone();
        let follow = self.followed.get_mut(key)?;

        let mut page_to_open = None;
        if let Some(operation) = operation.filter(|operation| operation.id == follow.id) {
            if let Some(url) = operation.authorization_url {
                if follow.opened.insert(url.clone()) && authorization_page_allowed(&url) {
                    page_to_open = Some(url);
                }
            }
        }

        if let Some(result) = result.filter(|result| result.id == follow.id) {
            self.followed.remove(key);
            if let Some(text) = result.notice {
                self.notify_succeeded(text);
            }
        }
        page_to_open
    }

    fn notify_succeeded(&mut self, text: LocalizedText) {
        if self.disposed {
            return;
        }
        self.seq += 1;
        self.state.notice = Some(ConnectorAccountNotice::Succeeded {
            seq: self.seq,
            text,
        });
    }

    fn notify_action_failed(&mut self) {
        if self.disposed {
            return;
        }
        self.seq += 1;
        self.state.notice = Some(ConnectorAccountNotice::ActionFailed { seq: self.seq });
    }
}

/// Parse the subset of WHATWG absolute-URL semantics needed by the authorization opener.
/// The returned scheme and hostname are canonical lowercase values; IPv6 hostnames retain brackets,
/// as `URL.hostname` does in the TypeScript implementation.
pub fn parse_authorization_url(url: &str) -> Option<(String, String)> {
    let colon = url.find(':')?;
    let scheme = url.get(..colon)?.to_ascii_lowercase();
    let mut chars = scheme.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    if scheme != "https" && scheme != "http" {
        return None;
    }

    // HTTP and HTTPS are special schemes: WHATWG URL parsing treats missing slashes and
    // backslashes like ordinary slashes (`https:example.com` is valid).
    let rest = url.get(colon + 1..)?;
    let rest = rest.trim_start_matches(|c| c == '/' || c == '\\');
    let end = rest
        .find(|c| matches!(c, '/' | '\\' | '?' | '#'))
        .unwrap_or(rest.len());
    let authority = rest.get(..end)?;
    if authority.is_empty() || authority.bytes().any(|b| b <= 0x20) {
        return None;
    }
    let host_port = authority.rsplit('@').next()?;
    if host_port.is_empty() {
        return None;
    }

    let (host, port) = if let Some(close) = host_port.strip_prefix('[').and_then(|s| s.find(']')) {
        let inner = host_port.get(1..close + 1)?;
        let remainder = host_port.get(close + 2..)?;
        let port = remainder.strip_prefix(':');
        if port.is_none() && !remainder.is_empty() {
            return None;
        }
        let address = Ipv6Addr::from_str(inner).ok()?;
        (format!("[{address}]"), port)
    } else {
        if host_port.contains(|c| c == '[' || c == ']') {
            return None;
        }
        let (host, port) = match host_port.split_once(':') {
            Some((host, port)) => {
                if port.contains(':') {
                    return None;
                }
                (host, Some(port))
            }
            None => (host_port, None),
        };
        (canonical_host(host)?, port)
    };
    if let Some(port) = port {
        if !port.is_empty()
            && (!port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u32>().ok()? > 65_535)
        {
            return None;
        }
    }
    Some((scheme, host))
}

fn canonical_host(host: &str) -> Option<String> {
    if host.is_empty()
        || host
            .chars()
            .any(|c| c.is_control() || matches!(c, ' ' | '/' | '\\' | '?' | '#' | '%'))
    {
        return None;
    }
    let lower = host.to_ascii_lowercase();
    Some(canonical_ipv4(&lower).unwrap_or(lower))
}

/// WHATWG IPv4 numbers permit decimal, octal, hexadecimal, and shortened forms.
fn canonical_ipv4(host: &str) -> Option<String> {
    let trailing_dot = host.ends_with('.');
    let body = if trailing_dot {
        &host[..host.len() - 1]
    } else {
        host
    };
    if body.is_empty()
        || !body.bytes().all(|b| {
            b.is_ascii_digit() || b == b'.' || b == b'x' || b == b'X' || (b'a'..=b'f').contains(&b)
        })
    {
        return None;
    }
    let mut pieces: Vec<&str> = body.split('.').collect();
    if pieces.last() == Some(&"") {
        pieces.pop();
    }
    if pieces.is_empty() || pieces.len() > 4 || pieces.iter().any(|piece| piece.is_empty()) {
        return None;
    }
    let mut numbers = Vec::with_capacity(pieces.len());
    for piece in &pieces {
        numbers.push(parse_ipv4_number(piece)?);
    }
    let last_index = numbers.len() - 1;
    for (index, number) in numbers.iter().enumerate() {
        let maximum = if index == last_index {
            256_u64.pow((4 - last_index) as u32)
        } else {
            256
        };
        if *number >= maximum {
            return None;
        }
    }
    let mut value = numbers[last_index];
    for (index, number) in numbers[..last_index].iter().enumerate() {
        value += number << (8 * (3 - index));
    }
    Some(format!(
        "{}.{}.{}.{}",
        (value >> 24) & 0xff,
        (value >> 16) & 0xff,
        (value >> 8) & 0xff,
        value & 0xff
    ))
}

fn parse_ipv4_number(piece: &str) -> Option<u64> {
    if piece.len() >= 2 && piece[..2].eq_ignore_ascii_case("0x") {
        let digits = &piece[2..];
        return if digits.is_empty() {
            Some(0)
        } else {
            u64::from_str_radix(digits, 16).ok()
        };
    }
    if piece.len() > 1 && piece.starts_with('0') {
        return u64::from_str_radix(&piece[1..], 8).ok();
    }
    piece.parse::<u64>().ok()
}

/// Whether the browser/native shell may open this authorization page.
pub fn authorization_page_allowed(url: &str) -> bool {
    parse_authorization_url(url)
        .is_some_and(|(scheme, hostname)| authorization_origin_allowed(&scheme, &hostname))
}

pub fn authorization_origin_allowed(scheme: &str, hostname: &str) -> bool {
    scheme == "https"
        || (scheme == "http" && matches!(hostname, "127.0.0.1" | "localhost" | "[::1]"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u139c::types::{
        ConnectorAccountActivationCopy, ConnectorAccountCopy, ConnectorAccountDisplay,
        ConnectorAccountOperationRef, ConnectorAccountPhase, ConnectorAccountResultRef,
    };

    fn entry(key: &str) -> ConnectorAccountEntry {
        entry_with(key, None, None)
    }

    fn entry_with(
        key: &str,
        operation: Option<ConnectorAccountOperationRef>,
        result: Option<ConnectorAccountResultRef>,
    ) -> ConnectorAccountEntry {
        ConnectorAccountEntry {
            key: key.into(),
            package_name: None,
            copy: ConnectorAccountCopy {
                title: "Fixture account".into(),
                hint: "Shared.".into(),
                activation: ConnectorAccountActivationCopy {
                    title: "Connect".into(),
                    body: "On.".into(),
                    connect: "Connect".into(),
                },
            },
            display: ConnectorAccountDisplay {
                phase: ConnectorAccountPhase::Disconnected,
                status: "Not connected".into(),
                badge: None,
                buttons: Vec::new(),
                connect: None,
                detail: None,
                notes: Vec::new(),
                failure: None,
            },
            operation,
            result,
        }
    }

    fn waiting(id: &str, url: Option<&str>) -> Option<ConnectorAccountOperationRef> {
        Some(ConnectorAccountOperationRef {
            id: id.into(),
            authorization_url: url.map(str::to_owned),
        })
    }

    #[test]
    fn mirrors_accounts_in_publication_order_and_restores_link_on_next_item() {
        let mut browser = BrowserAccounts::new();
        assert!(browser.state().linked);
        assert_eq!(
            browser.show(vec![entry("mcp:z"), entry("@acme/a")]).len(),
            0
        );
        assert_eq!(
            browser
                .state()
                .accounts
                .iter()
                .map(|entry| entry.key.as_str())
                .collect::<Vec<_>>(),
            ["mcp:z", "@acme/a"]
        );
        browser.carrier_failed();
        assert!(!browser.state().linked);
        browser.show(vec![entry("@acme/a")]);
        assert!(browser.state().linked);
        assert_eq!(browser.state().accounts.len(), 1);
    }

    #[test]
    fn opens_each_page_of_a_followed_operation_once_and_ignores_other_operations() {
        let mut browser = BrowserAccounts::new();
        browser.follow("fixture", "op-1".into());
        let pages = browser.show(vec![
            entry_with(
                "fixture",
                waiting("op-1", Some("https://example.com/a")),
                None,
            ),
            entry_with(
                "other",
                waiting("op-1", Some("https://example.com/other")),
                None,
            ),
        ]);
        assert_eq!(pages, ["https://example.com/a"]);
        assert!(
            browser
                .show(vec![entry_with(
                    "fixture",
                    waiting("op-1", Some("https://example.com/a")),
                    None,
                )])
                .is_empty()
        );
        assert_eq!(
            browser.show(vec![entry_with(
                "fixture",
                waiting("op-1", Some("http://127.0.0.1:8123/authorize")),
                None,
            )]),
            ["http://127.0.0.1:8123/authorize"]
        );
        assert!(
            browser
                .show(vec![entry_with(
                    "fixture",
                    waiting("op-2", Some("https://example.com/b")),
                    None,
                )])
                .is_empty()
        );
    }

    #[test]
    fn follow_after_delivery_opens_at_once_and_success_notice_is_reported_once() {
        let mut browser = BrowserAccounts::new();
        browser.show(vec![entry_with(
            "fixture",
            waiting("op-1", Some("https://example.com/a")),
            None,
        )]);
        assert_eq!(
            browser.follow("fixture", "op-1".into()),
            Some("https://example.com/a".into())
        );
        browser.show(vec![entry_with(
            "fixture",
            None,
            Some(ConnectorAccountResultRef {
                id: "op-2".into(),
                notice: Some("Other browser connected".into()),
            }),
        )]);
        assert!(browser.state().notice.is_none());
        browser.show(vec![entry_with(
            "fixture",
            None,
            Some(ConnectorAccountResultRef {
                id: "op-1".into(),
                notice: Some("Fixture connected".into()),
            }),
        )]);
        assert_eq!(
            browser.state().notice,
            Some(ConnectorAccountNotice::Succeeded {
                seq: 1,
                text: "Fixture connected".into(),
            })
        );
        browser.dismiss_notice();
        browser.show(vec![entry_with(
            "fixture",
            None,
            Some(ConnectorAccountResultRef {
                id: "op-1".into(),
                notice: Some("Fixture connected".into()),
            }),
        )]);
        assert!(browser.state().notice.is_none());
    }

    #[test]
    fn withdraws_follow_with_account_and_disposal_suppresses_all_local_output() {
        let mut browser = BrowserAccounts::new();
        browser.follow("fixture", "op-1".into());
        browser.show(vec![entry("other")]);
        assert!(
            browser
                .show(vec![entry_with(
                    "fixture",
                    waiting("op-1", Some("https://example.com/a")),
                    None,
                )])
                .is_empty()
        );

        browser.dispose();
        assert!(browser.follow("fixture", "op-1".into()).is_none());
        browser.failed();
        assert!(browser.state().notice.is_none());
        assert!(browser.show(vec![entry("fixture")]).is_empty());
    }

    #[test]
    fn failure_notices_have_fresh_sequence_numbers() {
        let mut browser = BrowserAccounts::new();
        browser.failed();
        browser.failed();
        assert_eq!(
            browser.state().notice,
            Some(ConnectorAccountNotice::ActionFailed { seq: 2 })
        );
    }

    #[test]
    fn authorization_policy_matches_special_scheme_and_loopback_url_canonicalization() {
        for url in [
            "not a url",
            "http://example.com/a",
            "javascript:alert(1)",
            "http://localhost.example.org/a",
            "http://localhost./a",
            "https://exa mple.com/",
            "https://example.com:bad/",
        ] {
            assert!(!authorization_page_allowed(url), "{url}");
        }
        for url in [
            "https://example.com/a",
            "https:example.com/a",
            "https:\\example.com/a",
            "http://localhost:1/a",
            "http://[::1]:1/a",
            "http://127.0.0.1:1/a",
            "http://127.1/a",
            "http://0x7f000001/a",
            "http://[0:0:0:0:0:0:0:1]/a",
        ] {
            assert!(authorization_page_allowed(url), "{url}");
        }
    }
}
