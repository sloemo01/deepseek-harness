//! Select the one Session a served viewer page presents.
use super::client_index::ViewerPageTarget;
use std::sync::Arc;
#[derive(Clone, Default)]
pub struct SessionListSnapshot {
    pub by_id: std::collections::HashSet<String>,
}
pub trait SessionListSource: Send + Sync {
    fn snapshot(&self) -> SessionListSnapshot;
    fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> Box<dyn FnOnce() + Send + Sync>;
}
pub struct ViewerSessionNavigator {
    pub target: ViewerPageTarget,
    pub sessions: Arc<dyn SessionListSource>,
    pub open_session: Arc<dyn Fn(String) + Send + Sync>,
}
impl ViewerSessionNavigator {
    pub fn target_session(&self) -> Option<String> {
        self.target.session_id.clone().filter(|id| !id.is_empty())
    }
    /// Open immediately when already listed, otherwise install a one-shot list listener. The
    /// subscription is removed before navigation, exactly as the browser implementation does, so a
    /// list renotification cannot recursively re-enter the listener.
    pub fn open_shared_session(&self) {
        let Some(wanted) = self.target_session() else {
            return;
        };
        if self.sessions.snapshot().by_id.contains(&wanted) {
            (self.open_session)(wanted);
            return;
        }
        let sessions = self.sessions.clone();
        let listener_sessions = sessions.clone();
        let open_session = self.open_session.clone();
        let opened = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let listener_opened = opened.clone();
        let unsubscribe_slot = Arc::new(std::sync::Mutex::new(
            None::<Box<dyn FnOnce() + Send + Sync>>,
        ));
        let listener_slot = unsubscribe_slot.clone();
        let unsubscribe = sessions.subscribe(Arc::new(move || {
            if listener_opened.load(std::sync::atomic::Ordering::Relaxed)
                || !listener_sessions.snapshot().by_id.contains(&wanted)
            {
                return;
            }
            if listener_opened.swap(true, std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            if let Some(unsubscribe) = listener_slot
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
            {
                unsubscribe()
            }
            open_session(wanted.clone());
        }));
        *unsubscribe_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(unsubscribe);
    }
}
