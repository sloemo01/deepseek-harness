//! Pending request to open a Session's share dialog after switching to it.
use std::sync::{Arc, RwLock};
type Opener = Arc<dyn Fn(String) + Send + Sync>;
static PENDING: RwLock<Option<String>> = RwLock::new(None);
static OPENER: RwLock<Option<Opener>> = RwLock::new(None);
fn write<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|p| p.into_inner())
}
pub fn set_managed_share_opener(open: Option<Opener>) {
    *write(&OPENER) = open;
}
pub fn open_managed_session(session_id: &str) {
    if let Some(open) = OPENER.read().unwrap_or_else(|p| p.into_inner()).clone() {
        open(session_id.to_owned())
    }
}
pub fn remember_managed_share(session_id: &str) {
    *write(&PENDING) = Some(session_id.to_owned());
}
pub fn take_managed_share(session_id: &str) -> bool {
    let mut pending = write(&PENDING);
    if pending.as_deref() == Some(session_id) {
        *pending = None;
        true
    } else {
        false
    }
}
pub fn forget_managed_share() {
    *write(&PENDING) = None;
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_is_consumed_once() {
        remember_managed_share("a");
        assert!(!take_managed_share("b"));
        assert!(take_managed_share("a"));
        assert!(!take_managed_share("a"));
        forget_managed_share();
    }
}
