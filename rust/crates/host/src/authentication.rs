//! Private parent/child credential for the desktop Host.
//!
//! Oracles: `apps/desktop/src/parent-authentication.ts`,
//! `apps/desktop-host/src/authentication.ts`, and
//! `packages/host/authentication-desktop/src/index.ts`. The shell owns the
//! credential: it is never placed in argv, logs, links, or view state.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::fmt;

pub const DESKTOP_SESSION_COOKIE: &str = "dsh-desktop-session";
const SECRET_BYTES: usize = 32;
const SECRET_CHARS: usize = 43;

/// 32 random bytes in canonical unpadded base64url. `Debug` is redacted and
/// there is deliberately no `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct DesktopSecret(String);

impl fmt::Debug for DesktopSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DesktopSecret(<redacted>)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidSecret;

impl fmt::Display for InvalidSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Desktop authentication message is invalid")
    }
}

impl std::error::Error for InvalidSecret {}

impl DesktopSecret {
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut bytes = [0u8; SECRET_BYTES];
        getrandom::fill(&mut bytes)?;
        Ok(Self(URL_SAFE_NO_PAD.encode(bytes)))
    }

    /// Accept only the canonical 43-character encoding the parent generates.
    pub fn parse(value: &str) -> Result<Self, InvalidSecret> {
        let shaped = value.len() == SECRET_CHARS
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
        let canonical = shaped
            && URL_SAFE_NO_PAD
                .decode(value)
                .is_ok_and(|bytes| URL_SAFE_NO_PAD.encode(bytes) == value);
        if canonical {
            Ok(Self(value.to_owned()))
        } else {
            Err(InvalidSecret)
        }
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    /// `Cookie` header value the shell attaches to its own Host requests.
    pub fn cookie(&self) -> String {
        format!("{DESKTOP_SESSION_COOKIE}={}", self.0)
    }

    /// Match one `Cookie` header. Duplicate session cookies are rejected.
    pub fn matches_cookie_header(&self, header: &str) -> bool {
        let mut value = None;
        for part in header.split(';') {
            let Some((name, candidate)) = part.split_once('=') else {
                continue;
            };
            if name.trim() != DESKTOP_SESSION_COOKIE {
                continue;
            }
            if value.is_some() {
                return false;
            }
            value = Some(candidate.trim());
        }
        value.is_some_and(|value| {
            value.len() == SECRET_CHARS
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                && constant_time_eq(value.as_bytes(), self.0.as_bytes())
        })
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

#[cfg(feature = "server")]
pub use admission::DesktopAdmission;

#[cfg(feature = "server")]
mod admission {
    use super::DesktopSecret;
    use crate::rpc::{Admission, Rejection};
    use axum::http::{HeaderMap, Method, Uri, header};
    use dsh_core::PeerId;

    /// Admits exactly one owner Peer: the shell holding the startup credential.
    pub struct DesktopAdmission {
        secret: DesktopSecret,
        peer: PeerId,
    }

    impl DesktopAdmission {
        pub fn new(secret: DesktopSecret, peer: PeerId) -> Self {
            Self { secret, peer }
        }
    }

    impl Admission for DesktopAdmission {
        fn admit(&self, headers: &HeaderMap, _: &Method, _: &Uri) -> Result<PeerId, Rejection> {
            let mut cookies = headers.get_all(header::COOKIE).iter();
            let (Some(cookie), None) = (cookies.next(), cookies.next()) else {
                return Err(Rejection::Unauthorized);
            };
            cookie
                .to_str()
                .ok()
                .filter(|cookie| self.secret.matches_cookie_header(cookie))
                .map(|_| self.peer.clone())
                .ok_or(Rejection::Unauthorized)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_secrets_round_trip_and_stay_redacted() {
        let secret = DesktopSecret::generate().unwrap();
        assert_eq!(secret.expose().len(), SECRET_CHARS);
        assert_eq!(DesktopSecret::parse(secret.expose()), Ok(secret.clone()));
        assert_ne!(DesktopSecret::generate().unwrap(), secret);
        assert!(!format!("{secret:?}").contains(secret.expose()));
    }

    #[test]
    fn non_canonical_secrets_are_rejected() {
        let valid = DesktopSecret::generate().unwrap();
        let mut last = valid.expose().to_owned();
        // The final character carries 4 unused bits; 'B' sets one of them.
        last.replace_range(42.., "B");
        for input in ["", "short", &format!("{}=", &valid.expose()[..42]), &last] {
            if input == valid.expose() {
                continue;
            }
            assert_eq!(DesktopSecret::parse(input), Err(InvalidSecret), "{input:?}");
        }
    }

    #[test]
    fn cookie_matching_follows_the_desktop_provider() {
        let secret = DesktopSecret::generate().unwrap();
        let other = DesktopSecret::generate().unwrap();
        assert!(secret.matches_cookie_header(&secret.cookie()));
        assert!(secret.matches_cookie_header(&format!("theme=dark; {}", secret.cookie())));
        assert!(!secret.matches_cookie_header(&other.cookie()));
        assert!(!secret.matches_cookie_header(&format!(
            "{}; {}",
            secret.cookie(),
            secret.cookie()
        )));
        assert!(!secret.matches_cookie_header("theme=dark"));
    }
}
