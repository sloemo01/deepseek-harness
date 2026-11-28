//! Pure replay-safe render intents for runtime inspection.

use serde::Serialize;
use serde_json::Value;

/// Exact generic-card projection owned by `dsh-tools`' presentation contract.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GenericCallView {
    pub card: &'static str,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<&'static str>,
    #[serde(rename = "rawInput", skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locations: Option<Value>,
}

/// Validated optional query target accepted by the tool schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectCallTarget {
    pub platform: String,
    pub provider: String,
    pub method: String,
}

/// Validated presentation arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectCallArgs {
    pub query: Option<InspectCallTarget>,
}

/// Render a provider directory or one exact query.
pub fn present_inspect_call(args: &InspectCallArgs) -> GenericCallView {
    let title = match &args.query {
        None => "List Cordis Inspect Providers".to_owned(),
        Some(query) => format!(
            "Query Cordis {} {}.{}",
            query.platform, query.provider, query.method
        ),
    };
    GenericCallView {
        card: "generic",
        title,
        kind: Some("read"),
        raw_input: None,
        content: None,
        locations: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_match_oracle() {
        assert_eq!(
            present_inspect_call(&InspectCallArgs { query: None }).title,
            "List Cordis Inspect Providers"
        );
        let view = present_inspect_call(&InspectCallArgs {
            query: Some(InspectCallTarget {
                platform: "client".to_owned(),
                provider: "Slots".to_owned(),
                method: "listSubTree".to_owned(),
            }),
        });
        assert_eq!(view.card, "generic");
        assert_eq!(view.kind, Some("read"));
        assert_eq!(view.title, "Query Cordis client Slots.listSubTree");
    }
}
