//! Default responses for every Remote endpoint the web assembly calls while
//! booting and rendering with no sessions, workspaces, or custom settings.

use std::collections::HashMap;

use serde_json::{Value, json};

/// Native representation of the RemoteMock table: unary endpoint values or
/// failures plus scripted streams. Values preserve the oracle JSON verbatim.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteTable {
    pub unary: HashMap<String, Result<Value, RemoteFailureValue>>,
    pub streams: Vec<String>,
    pub stream: HashMap<String, Vec<Value>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteFailureValue {
    pub code: String,
    pub message: String,
    pub details: Value,
}

fn ok(value: Value) -> Result<Value, RemoteFailureValue> {
    Ok(value)
}

/// Default responses of boot-time Remote endpoints.
pub fn remote_default_responses() -> RemoteTable {
    let unary = HashMap::from([
        ("session/list".into(), ok(json!({ "items": [] }))),
        ("workspace/initializeDefault".into(), ok(Value::Null)),
        (
            "settings/describe".into(),
            ok(json!({ "writable": true, "hasDocument": false, "namespaces": [] })),
        ),
        (
            "remoteConnection/status".into(),
            ok(
                json!({ "url": "http://localhost:3000/", "availability": "unreachable-host", "loginUrlAllowed": true, "ticket": "none", "pollIntervalMs": 1000 }),
            ),
        ),
        (
            "remoteConnection/loginUrl".into(),
            Err(RemoteFailureValue {
                code: "remote-connection/token-unavailable".into(),
                message: "Token login is not enabled for this Host.".into(),
                details: json!({}),
            }),
        ),
        (
            "session/modelCatalog".into(),
            ok(json!({
                "default": { "provider": "deepseek-official", "model": "deepseek-v4-flash" },
                "routableProviders": [], "groups": [], "failures": []
            })),
        ),
        ("agentPresets/list".into(), ok(json!({ "presets": [] }))),
        (
            "dynamicCordisRunner/syncInspectManifest".into(),
            ok(Value::Null),
        ),
        ("dynamicCordisRunner/inventory".into(), ok(json!([]))),
        ("credentials/describe".into(), ok(json!({}))),
        (
            "web/listProviders".into(),
            ok(json!({ "search": [], "fetch": [] })),
        ),
        (
            "permissionPresets/catalog".into(),
            ok(json!({ "options": [] })),
        ),
        ("account/getProfile".into(), ok(Value::Null)),
        ("account/getBalance".into(), ok(Value::Null)),
        ("account/getNotifications".into(), ok(Value::Null)),
        ("account/getNotificationContent".into(), ok(Value::Null)),
        ("account/reportNotificationEvent".into(), ok(json!(true))),
    ]);
    let stream = HashMap::from([
        (
            "sessionStatus/follow".into(),
            vec![json!({ "type": "baseline", "items": [] })],
        ),
        (
            "session/control".into(),
            vec![json!({ "type": "baseline", "value": { "projections": {} } })],
        ),
        (
            "account/watch".into(),
            vec![json!({
                "type": "snapshot",
                "state": {
                    "status": "signed-out", "attempt": null,
                    "links": {
                        "usageUrl": "https://platform.deepseek.com/usage",
                        "topUpUrl": "https://platform.deepseek.com/top_up"
                    }
                }
            })],
        ),
        (
            "workspace/follow".into(),
            vec![
                json!({ "type": "baseline", "value": { "items": [], "archivedSessionIds": [], "pinnedSessionIds": [] } }),
            ],
        ),
        (
            "remoteAccess/follow".into(),
            vec![json!({ "type": "baseline", "owner": true })],
        ),
        ("terminal/watch".into(), vec![json!([])]),
        (
            "connectorAccounts/watch".into(),
            vec![json!({ "accounts": [] })],
        ),
        ("pluginEvents/follow".into(), vec![]),
    ]);
    RemoteTable {
        unary,
        streams: vec!["session/follow".into()],
        stream,
    }
}
