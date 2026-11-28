use super::{ConfigForm, Listener, RemoteFailure, Subscription};
use dsh_prelude::{
    futures::{FutureExt, future::LocalBoxFuture},
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
};
use std::{cell::Cell, rc::Rc};

pub const DEVELOPER_TOOLS_NAMESPACE: &str = "ui-settings";
pub const DEVELOPER_TOOLS_ENABLED_FIELD: &str = "enabled";
/// This domain contributes its own UI; do not also generate a Settings page.
pub const DEVELOPER_TOOLS_AUTO_GENERATE: bool = false;

/// Presentation configuration for the owning Host plugin's settings entry.
pub trait SettingsHostPresentation {
    /// Apply the auto-generation option to this plugin; restore it on disposal.
    fn configure_auto_generate(&self, auto_generate: bool) -> Subscription;
}

/// The Host apply effect for this entry. The settings provider discovers its
/// volatile field through the composition schema.
pub fn mount_developer_tools(host: &dyn SettingsHostPresentation) -> Subscription {
    host.configure_auto_generate(DEVELOPER_TOOLS_AUTO_GENERATE)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default)]
pub struct DeveloperToolsSettings {
    pub enabled: bool,
}

impl Default for DeveloperToolsSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Portable Host schema, with the composition field marked volatile.
pub fn developer_tools_schema() -> Value {
    json!({
        "uid": 0,
        "refs": {
            "0": {"type": "object", "meta": {"default": {}}, "dict": {"enabled": 1}},
            "1": {"type": "boolean", "meta": {"default": DeveloperToolsSettings::default().enabled, "volatile": true}}
        }
    })
}

/// Observable boolean projection of the accepted Host preference.
#[derive(Clone)]
pub struct DeveloperToolsPreference(ConfigForm);

impl DeveloperToolsPreference {
    pub fn new(form: ConfigForm) -> Self {
        Self(form)
    }

    /// Fail closed before settings have been accepted.
    pub fn enabled(&self) -> bool {
        self.0
            .get_snapshot()
            .value
            .as_ref()
            .and_then(|value| value.get(DEVELOPER_TOOLS_ENABLED_FIELD))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// Observe changes to the boolean only, not unrelated revision changes.
    pub fn subscribe(&self, listener: Listener) -> Subscription {
        let preference = self.clone();
        let previous = Cell::new(self.enabled());
        self.0.subscribe(Rc::new(move || {
            let next = preference.enabled();
            if next != previous.replace(next) {
                listener();
            }
        }))
    }

    pub fn set_enabled(&self, enabled: bool) -> LocalBoxFuture<'static, Result<(), RemoteFailure>> {
        let write = self
            .0
            .set(DEVELOPER_TOOLS_ENABLED_FIELD, Value::Bool(enabled));
        async move {
            if write.await? {
                Ok(())
            } else {
                Err(RemoteFailure::Refused(
                    "Developer tools preference was not saved".into(),
                ))
            }
        }
        .boxed_local()
    }
}
