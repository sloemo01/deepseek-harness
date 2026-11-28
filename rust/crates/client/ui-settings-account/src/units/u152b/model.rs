//! Renderer-facing account data and asynchronous host commands.

use dsh_ui_prelude::gpui::{AnyElement, Bounds, ImageSource, Pixels, SharedString};

/// The host's sanitized sign-in phase; no credential or token crosses this interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Initializing,
    WaitingBrowser,
    Exchanging,
    Committing,
    Succeeded,
    Cancelled,
    Expired,
    Failed,
}

impl Phase {
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Initializing | Self::WaitingBrowser | Self::Exchanging | Self::Committing
        )
    }

    pub fn status_key(self) -> Option<&'static str> {
        Some(match self {
            Self::Initializing => "initializing",
            Self::WaitingBrowser => "waiting",
            Self::Exchanging | Self::Committing => "completing",
            Self::Expired => "expired",
            Self::Failed => "failed",
            Self::Succeeded | Self::Cancelled => return None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Attempt {
    pub id: SharedString,
    /// A non-secret browser continuation URL from the host.
    pub authorize_url: Option<SharedString>,
    pub phase: Phase,
    pub no_response: bool,
}

/// Account links are available even when a detail query fails.
#[derive(Clone, Debug)]
pub struct Identity {
    pub signed_in: bool,
    pub attempt: Option<Attempt>,
    pub usage_url: SharedString,
    pub top_up_url: SharedString,
    /// Origin (root path) of the usage URL, resolved by the host.
    pub account_url: SharedString,
}

#[derive(Clone, Debug)]
pub enum Query<T> {
    Ready(T),
    Failed,
}

#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub id: Option<SharedString>,
    pub name: Option<SharedString>,
    pub contact: Option<SharedString>,
    pub avatar_url: Option<SharedString>,
}

#[derive(Clone, Debug)]
pub struct Wallet {
    /// Validated decimal string, as received from the account service.
    pub balance: String,
    pub cny: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Balance {
    pub purchased: Vec<Wallet>,
    pub granted: Vec<Wallet>,
}

impl Balance {
    pub fn funded(&self) -> bool {
        self.purchased
            .iter()
            .chain(&self.granted)
            .any(Wallet::positive)
    }
}

impl Wallet {
    pub fn positive(&self) -> bool {
        !self.balance.starts_with('-')
            && self
                .balance
                .split(['e', 'E'])
                .next()
                .is_some_and(|n| n.bytes().any(|b| matches!(b, b'1'..=b'9')))
    }

    pub fn display(&self, separator: char) -> String {
        let symbol = if self.cny { '¥' } else { '$' };
        let input = &self.balance;
        let negative = input.starts_with('-');
        let magnitude = input.trim_start_matches(['-', '+']);
        let (coefficient, exponent) = magnitude
            .split_once(['e', 'E'])
            .map_or((magnitude, 0), |(digits, exponent)| {
                (digits, exponent.parse::<i32>().unwrap_or_default())
            });
        let (head, tail) = coefficient.split_once('.').unwrap_or((coefficient, ""));
        let digits = format!("{head}{tail}");
        let significant = digits.trim_start_matches('0');
        if significant.is_empty() {
            return format!("{symbol}0.00");
        }
        let point = head.len() as i32 + exponent - (digits.len() - significant.len()) as i32;
        if point < -1 {
            return if negative {
                format!("-{symbol}0.01")
            } else {
                format!("<{symbol}0.01")
            };
        }
        let at = |index: i32| {
            usize::try_from(index)
                .ok()
                .and_then(|index| significant.as_bytes().get(index))
                .map_or(b'0', |d| *d)
        };
        let mut cents = (0..(point + 2)).map(at).collect::<Vec<_>>();
        if negative && at(point + 2) >= b'5' {
            let mut carry = true;
            for digit in cents.iter_mut().rev() {
                if *digit == b'9' {
                    *digit = b'0';
                } else {
                    *digit += 1;
                    carry = false;
                    break;
                }
            }
            if carry {
                cents.insert(0, b'1');
            }
        }
        while cents.len() < 3 {
            cents.insert(0, b'0');
        }
        let integer = cents.len() - 2;
        let mut out = String::new();
        if negative {
            out.push('-');
        }
        out.push(symbol);
        for (index, digit) in cents.iter().enumerate() {
            if index == integer {
                out.push('.');
            } else if index != 0 && index < integer && (integer - index) % 3 == 0 {
                out.push(separator);
            }
            out.push(char::from(*digit));
        }
        out
    }
}

/// Safe picture loaded without a referring URL. The host owns requests and retries.
#[derive(Clone)]
pub struct Avatar {
    pub generation: u64,
    pub image: ImageSource,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub identity: Option<Identity>,
    pub profile: Option<Query<Profile>>,
    pub balance: Option<Query<Balance>>,
    pub avatar: Option<Avatar>,
    pub stream_failed: bool,
    pub login_failed: bool,
    pub login_visible: bool,
    pub model_onboarding: bool,
}

impl Snapshot {
    pub fn signed_in(&self) -> bool {
        self.identity.as_ref().is_some_and(|view| view.signed_in)
    }

    pub fn attempt(&self) -> Option<&Attempt> {
        self.identity.as_ref()?.attempt.as_ref()
    }

    pub fn profile(&self) -> Option<&Profile> {
        match &self.profile {
            Some(Query::Ready(profile)) => Some(profile),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Usage,
    TopUp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignOutImpact {
    Idle,
    Running,
    Unknown,
}

impl SignOutImpact {
    pub fn description(self) -> &'static str {
        match self {
            Self::Idle => "signOutDescription",
            Self::Running => "signOutRunningDescription",
            Self::Unknown => "signOutUnknownDescription",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Welcome,
    Credit,
    Purpose,
    Process,
    Done,
}

impl Step {
    pub fn previous(self) -> Self {
        match self {
            Self::Credit => Self::Welcome,
            Self::Purpose => Self::Credit,
            Self::Process => Self::Purpose,
            _ => self,
        }
    }

    pub fn analytics_key(self) -> Option<&'static str> {
        match self {
            Self::Welcome => Some("onboarding_welcome"),
            Self::Credit => Some("onboarding_recharge"),
            Self::Purpose => Some("onboarding_use_case"),
            Self::Process => Some("onboarding_process"),
            Self::Done => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Office,
    Development,
    Both,
}

impl Purpose {
    pub fn toggle(current: Option<Self>, choice: Self) -> Option<Self> {
        use Purpose::*;
        match (current, choice) {
            (None, _) => Some(choice),
            (Some(old), new) if old == new => None,
            (Some(Both), Office) => Some(Development),
            (Some(Both), Development) => Some(Office),
            _ => Some(Both),
        }
    }

    pub fn selected(self, card: Self) -> bool {
        self == card || self == Self::Both
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Process {
    Compact,
    Standard,
    Detailed,
}

impl Process {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Standard, Self::Detailed];

    pub fn advance(self, direction: isize) -> Self {
        Self::ALL[((self as isize + direction).rem_euclid(3)) as usize]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    Loading,
    Saving,
    Error,
    #[default]
    Ready,
}

/// The persistence owner projects acknowledged and in-flight progress into this snapshot.
#[derive(Clone, Debug, Default)]
pub struct Onboarding {
    pub visible: bool,
    pub status: Status,
    pub settings_error: bool,
    pub step: Step,
    pub purpose: Option<Purpose>,
    pub process: Option<Process>,
    /// Captured on entry to the credit step; subsequent balances do not reorder its actions.
    pub credit_funded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnboardingChange {
    Step(Step),
    Purpose(Option<Purpose>),
    Process(Process),
    Complete,
    Skip,
    Retry,
}

/// Events emitted to the Account service, settings shell, and Platform service.
#[derive(Clone, Debug)]
pub enum Command {
    RefreshAccount,
    RefreshDetails,
    AvatarFailed {
        generation: u64,
    },
    OpenSettings {
        account: bool,
    },
    Contact,
    SetLoginVisible(bool),
    SetModelOnboarding(bool),
    CompleteModelOnboarding,
    UseApiKey {
        model_onboarding: bool,
    },
    Start {
        request: u64,
    },
    Cancel {
        request: u64,
        attempt: SharedString,
    },
    CheckRunning {
        request: u64,
    },
    SignOut {
        request: u64,
    },
    OpenExternal(SharedString),
    CopyAuthorization {
        attempt: SharedString,
        url: SharedString,
        dark: bool,
    },
    OpenAuthorization {
        url: SharedString,
        dark: bool,
    },
    Onboarding(OnboardingChange),
    OnboardingVisible(bool),
    OnboardingWindowActive(bool),
    OpenPlatform {
        generation: u64,
        page: Page,
    },
    PlatformBounds {
        generation: u64,
        bounds: Bounds<Pixels>,
    },
    ClosePlatform {
        generation: u64,
    },
    HoldQuota,
    ReleaseQuota,
    DismissQuota,
    Track {
        event: &'static str,
        page: &'static str,
        button: Option<&'static str>,
        selected: Option<&'static str>,
    },
}

/// Integration inserts the native extension element only while its notification slot is active.
pub type Notices = Box<dyn Fn(bool) -> AnyElement>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balances_preserve_subcent_display_and_negative_rounding() {
        for (amount, display) in [
            ("0.000", "$0.00"),
            ("0.0001", "<$0.01"),
            ("-0.0099", "-$0.01"),
            ("12.995", "$12.99"),
            ("-12.995", "-$13.00"),
            ("1234.56", "$1,234.56"),
            ("1e-2", "$0.01"),
            ("-1.234e2", "-$123.40"),
        ] {
            assert_eq!(
                Wallet {
                    balance: amount.into(),
                    cny: false
                }
                .display(','),
                display
            );
        }
    }

    #[test]
    fn choices_toggle_independently_and_process_wraps() {
        assert_eq!(
            Purpose::toggle(Some(Purpose::Office), Purpose::Development),
            Some(Purpose::Both)
        );
        assert_eq!(
            Purpose::toggle(Some(Purpose::Both), Purpose::Office),
            Some(Purpose::Development)
        );
        assert_eq!(Process::Compact.advance(-1), Process::Detailed);
    }
}
