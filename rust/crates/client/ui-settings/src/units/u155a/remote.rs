use dsh_prelude::{
    futures::future::LocalBoxFuture,
    serde::{Deserialize, Deserializer, Serialize},
    serde_json::Value,
};
use std::rc::Rc;

fn present<'de, D: Deserializer<'de>>(de: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(de).map(Some)
}

/// Complete settings.describe result. Namespace order is the Host's order.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SettingsDescribeView {
    pub namespaces: Vec<SettingsNamespaceView>,
    pub writable: bool,
    pub has_document: bool,
}

/// Redacted effective, composition and user layers returned by the Host.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SettingsNamespaceView {
    pub ns: String,
    pub auto_generate: bool,
    pub schema: Value,
    pub value: Value,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub base: Option<Value>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub user: Option<Value>,
    pub applies: SettingsApplies,
    pub secrets: Vec<SettingsSecretView>,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum SettingsApplies {
    Live,
}

/// Presence only; a secret's value must never cross this boundary.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SettingsSecretView {
    pub path: Vec<String>,
    pub set: bool,
}

/// One path operation on a Host-owned user layer.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", tag = "op", rename_all = "lowercase")]
pub enum SettingsPathOp {
    Set { path: Vec<String>, value: Value },
    Unset { path: Vec<String> },
}

/// Host business failures are distinct from failed transport operations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteFailure {
    Refused(String),
    Transport(String),
}

impl RemoteFailure {
    pub fn message(self) -> String {
        match self {
            Self::Refused(message) | Self::Transport(message) => message,
        }
    }
}

/// Client-facing adapter of the Host's settings remote. Futures resume on
/// the client owner thread; the adapter owns I/O and never writes client-side files.
pub trait SettingsRemote {
    fn describe(&self) -> LocalBoxFuture<'_, Result<SettingsDescribeView, RemoteFailure>>;
    fn mutate(
        &self,
        ns: String,
        ops: Vec<SettingsPathOp>,
        expected_revision: Option<u64>,
    ) -> LocalBoxFuture<'_, Result<SettingsNamespaceView, RemoteFailure>>;
}

/// Schedule an owned future on the UI executor, deferring its first poll.
/// Unobserved read/write results still settle, as with the TS promise API.
pub type Spawn = Rc<dyn Fn(LocalBoxFuture<'static, ()>)>;
