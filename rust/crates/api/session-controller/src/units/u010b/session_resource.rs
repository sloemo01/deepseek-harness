//! Default identity extraction for the `session` resource kind.

use crate::units::u003::wire::SessionId;
use serde_json::Value;
use std::collections::BTreeMap;

/// Ordered Remote parameter description relevant to resource extraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypertResourceParameter {
    pub name: String,
    pub wire: String,
}

/// Validated wire arguments and their ordered parameter descriptions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypertResourceResolveInput {
    pub args: BTreeMap<String, Value>,
    pub parameters: Vec<TypertResourceParameter>,
}

fn object_value(value: &Value) -> Option<&serde_json::Map<String, Value>> {
    value.as_object()
}

fn session_id_value(value: Option<&Value>) -> Option<SessionId> {
    value.and_then(Value::as_str).map(SessionId::from)
}

/// Extract the Session resource from an ID or a history address.
///
/// A top-level `sessionId` parameter wins. Otherwise the first object parameter
/// carrying `sessionId` or an `address` supplies the resource; as in the oracle,
/// the first object parameter terminates the scan even when it carries neither.
pub fn resolve_session_resource(
    input: &TypertResourceResolveInput,
) -> Result<Option<SessionId>, String> {
    if let Some(session_parameter) = input
        .parameters
        .iter()
        .find(|parameter| parameter.name == "sessionId" || parameter.wire == "sessionId")
    {
        return Ok(session_id_value(input.args.get(&session_parameter.wire)));
    }

    for parameter in &input.parameters {
        let Some(request) = input.args.get(&parameter.wire).and_then(object_value) else {
            continue;
        };
        let has_session_id = request.contains_key("sessionId");
        let has_address = request.contains_key("address");
        if has_session_id && has_address {
            return Err(
                "Session resource request must not contain both sessionId and address".to_owned(),
            );
        }
        if has_session_id {
            return Ok(session_id_value(request.get("sessionId")));
        }
        let Some(address) = request.get("address").and_then(object_value) else {
            return Ok(None);
        };
        return Ok(match address.get("kind").and_then(Value::as_str) {
            Some("session") => session_id_value(address.get("sessionId")),
            Some("subagent") => session_id_value(address.get("childSessionId")),
            _ => None,
        });
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::{TypertResourceParameter, TypertResourceResolveInput, resolve_session_resource};
    use crate::units::u003::wire::SessionId;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn input(
        args: BTreeMap<String, serde_json::Value>,
        names: &[&str],
    ) -> TypertResourceResolveInput {
        TypertResourceResolveInput {
            args,
            parameters: names
                .iter()
                .map(|name| TypertResourceParameter {
                    name: (*name).into(),
                    wire: (*name).into(),
                })
                .collect(),
        }
    }

    #[test]
    fn top_level_session_id_wins() {
        let args = BTreeMap::from([("sessionId".to_owned(), json!("s1"))]);
        assert_eq!(
            resolve_session_resource(&input(args, &["sessionId"])).unwrap(),
            Some(SessionId::from("s1"))
        );
    }

    #[test]
    fn subagent_address_uses_child_session() {
        let args = BTreeMap::from([(
            "request".to_owned(),
            json!({"address":{"kind":"subagent","parentSessionId":"p","childSessionId":"c","mode":"continuable"}}),
        )]);
        assert_eq!(
            resolve_session_resource(&input(args, &["request"])).unwrap(),
            Some(SessionId::from("c"))
        );
    }

    #[test]
    fn conflicting_identity_members_fail_loudly() {
        let args = BTreeMap::from([(
            "request".to_owned(),
            json!({"sessionId":"s","address":{"kind":"session","sessionId":"s"}}),
        )]);
        assert!(resolve_session_resource(&input(args, &["request"])).is_err());
    }
}
