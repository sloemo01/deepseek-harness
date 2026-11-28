// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/client/ui-connector-account/src/client/components.tsx
pub type FaceProps = InjectFace;


// source: packages/client/ui-connector-account/src/client/components.tsx
pub type BundleFaceProps = InjectFace;


// source: packages/client/ui-connector-account/src/client/locales.ts
pub type ConnectorAccountKey = KeyofTypeofZh;


// source: packages/client/ui-connector-account/src/client/types.ts
pub type ConnectorAccountNotice = ReadonlySeqNumberReadonlyKindSucceededReadonlyTextLocalizedTextReadonlySeqNumberReadonlyKindActionFailed;


// source: packages/client/ui-connector-account/src/client/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountsState {
    pub accounts: ReadonlyMap,
    pub linked: bool,
    pub notice: Option<ConnectorAccountNotice>,
}


// source: packages/client/ui-connector-account/src/client/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountFace {
    pub hooks: serde_json::Value,
    pub start: ClientRemoteConnectorAccountsStart,
    pub cancel: ClientRemoteConnectorAccountsCancel,
    #[serde(rename = "resolveText")]
    pub resolve_text: TextLocalizedTextString,
    pub follow: KeyStringIdConnectorOperationIdVoid,
    pub failed: Void,
    #[serde(rename = "dismissNotice")]
    pub dismiss_notice: Void,
}


// source: packages/client/ui-connector-account/src/client/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorBundleAccountFace {
    pub account: String,
}


// source: packages/client/ui-connector-account/src/index.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Registered {
    #[serde(rename = "packageName")]
    pub package_name: Option<String>,
    pub entry: ConnectorAccountEntry,
    pub refresh: Void,
    pub start: OperationStringConnectorOperationIdPromise,
    pub cancel: IdConnectorOperationIdPromise,
}


// source: packages/client/ui-connector-account/src/types.ts
pub type ConnectorOperationId = Branded;


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorOperation {
    pub id: ConnectorOperationId,
    pub kind: Kind,
    pub phase: Phase,
    pub cancellable: bool,
    #[serde(rename = "authorizationUrl")]
    pub authorization_url: Option<String>,
}


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorOperationResult {
    pub id: ConnectorOperationId,
    pub kind: Kind,
    pub outcome: String,
    pub failure: Option<Failure>,
}


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountView {
    pub account: Account,
    pub operation: Option<ConnectorOperation>,
    pub result: Option<ConnectorOperationResult>,
}


// source: packages/client/ui-connector-account/src/types.ts
pub type AnyConnectorAccountView = ConnectorAccountView;


// source: packages/client/ui-connector-account/src/types.ts
pub type ConnectorOperationKindOf = NonNullable;


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum ConnectorAccountPhase {
    #[serde(rename = "checking")]
    Checking,
    #[serde(rename = "connecting")]
    Connecting,
    #[serde(rename = "connected")]
    Connected,
    #[serde(rename = "disconnected")]
    Disconnected,
    #[serde(rename = "unavailable")]
    Unavailable,
}


// source: packages/client/ui-connector-account/src/types.ts
pub type ConnectorAccountCommand = ReadonlyKindStartReadonlyOperationStringCancelTheOperationInProgressWhenItIsCancellableReadonlyKindCancelOpenTheCurrentOperationSAuthorizationPageAgainInThisBrowserReadonlyKindOpen;


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountConfirmation {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub label: LocalizedText,
}


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountButton {
    pub label: LocalizedText,
    pub command: ConnectorAccountCommand,
    pub variant: Option<String>,
    pub confirm: Option<ConnectorAccountConfirmation>,
}


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountNote {
    pub text: LocalizedText,
    pub button: Option<ConnectorAccountButton>,
}


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountFailure {
    pub text: LocalizedText,
    pub details: Option<Vec<String>>,
}


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountDisplay {
    pub phase: ConnectorAccountPhase,
    pub status: LocalizedText,
    pub badge: Option<LocalizedText>,
    pub buttons: Vec<ConnectorAccountButton>,
    pub connect: Option<Extract>,
    pub detail: Option<LocalizedText>,
    pub notes: Vec<ConnectorAccountNote>,
    pub failure: Option<ConnectorAccountFailure>,
}


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountCopy {
    pub title: LocalizedText,
    pub hint: LocalizedText,
    pub activation: serde_json::Value,
}


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountEntry {
    pub key: String,
    #[serde(rename = "packageName")]
    pub package_name: Option<String>,
    pub copy: ConnectorAccountCopy,
    pub display: ConnectorAccountDisplay,
    pub operation: Option<serde_json::Value>,
    pub result: Option<serde_json::Value>,
}


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountsView {
    pub accounts: Vec<ConnectorAccountEntry>,
}


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountSource {

}


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountOperation {
    pub kind: Kind,
    pub notice: Option<LocalizedText>,
}


// source: packages/client/ui-connector-account/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ConnectorAccountRegistration {
    pub key: String,
    #[serde(rename = "packageName")]
    pub package_name: Option<String>,
    pub source: ConnectorAccountSource,
    pub operations: Vec<ConnectorAccountOperation>,
    pub copy: ConnectorAccountCopy,
    pub present: ViewViewConnectorAccountDisplay,
}
