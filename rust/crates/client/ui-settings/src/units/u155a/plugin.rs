use super::{
    ConfigForms, Listener, SettingsDescribeMirror, SettingsRemote, SettingsSchemaService, Spawn,
    Subscription,
};
use dsh_prelude::futures::future::LocalBoxFuture;
use std::rc::Rc;

/// Client invalidations from the forwarded settings event and connection lifecycle.
pub trait SettingsEvents {
    /// Subscribe to `settings/document-updated` (only after a Host commit).
    fn on_document_updated(&self, listener: Listener) -> Subscription;
    /// Subscribe to `connection/reset`.
    fn on_connection_reset(&self, listener: Listener) -> Subscription;
}

/// Plugin-owned settings services and invalidation subscriptions.
pub struct SettingsClient {
    invalidations: Vec<Subscription>,
    pub forms: ConfigForms,
    pub schema: Rc<SettingsSchemaService>,
}

impl SettingsClient {
    /// Start one eager read and bind subsequent Host/connection invalidations.
    pub fn mount(
        remote: Rc<dyn SettingsRemote>,
        events: &dyn SettingsEvents,
        spawn: Spawn,
        schema: Rc<SettingsSchemaService>,
    ) -> Self {
        let mirror = SettingsDescribeMirror::new(remote.clone(), spawn.clone());
        let refresh = Rc::new({
            let mirror = mirror.clone();
            move || drop(mirror.load())
        });
        let invalidations = vec![
            events.on_document_updated(refresh.clone()),
            events.on_connection_reset(refresh),
        ];
        let forms = ConfigForms::new(mirror, schema.clone(), remote, spawn);
        Self {
            invalidations,
            forms,
            schema,
        }
    }

    /// Unsubscribe invalidations immediately and drain active namespace writes.
    pub fn shutdown(mut self) -> LocalBoxFuture<'static, ()> {
        self.invalidations.clear();
        self.forms.dispose()
    }
}
