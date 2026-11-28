use super::*;
use crate::units::u108a::{BrowserUseProviderName, BrowserUseRegistry};
use serde_json::json;

#[test]
fn same_name_conflicts_until_the_registration_is_released() {
    let registry = BrowserUseRegistry::default();
    assert!(registry.provider_name().is_none());
    let old = registry
        .register(BrowserUseProviderName::new("playwright-mcp"))
        .unwrap();
    let duplicate = registry
        .register(BrowserUseProviderName::new("playwright-mcp"))
        .err()
        .unwrap();
    assert_eq!(
        duplicate.to_string(),
        "browser use provider \"playwright-mcp\" is already registered"
    );
    assert_eq!(registry.provider_name().unwrap().as_str(), "playwright-mcp");
    drop(old);
    assert!(registry.provider_name().is_none());
    assert!(
        registry
            .register(BrowserUseProviderName::new("stagehand-native"))
            .is_ok()
    );
}

struct Fixture;

#[async_trait]
impl Driver for Fixture {
    async fn execute(&self, name: &str, input: Value, _: &ToolContext) -> Result<Value, ToolError> {
        assert_eq!(name, "fixture");
        match input["action"].as_str().unwrap() {
            "ok" => Ok(json!([])),
            "malformed" => Ok(Value::Null),
            _ => Err(ToolError::new(
                "FixtureError",
                "DRIVER_FAILED",
                "driver unavailable",
            )),
        }
    }

    fn present_call(&self, name: &str, input: &Value) -> Option<Value> {
        Some(json!({"name":name, "action":input["action"]}))
    }

    fn present_result(&self, _: &str, result: &Value) -> Option<Value> {
        result.as_array().map(|items| json!({"count":items.len()}))
    }
}

#[tokio::test]
async fn validates_actions_and_results_without_changing_provider_cards_or_failures() {
    let context = ToolContext {
        cwd: Default::default(),
        cancellation: Default::default(),
    };
    let schema = ToolSchema {
        defer_loading: None,
        name: "fixture".into(),
        description: "Fixture action".into(),
        parameters: json!({"type":"object","required":["action"],"properties":{"action":{"enum":["ok","malformed","unavailable"]}}})
            .as_object()
            .expect("fixture parameters object")
            .clone(),
    };
    let tool = DriverTool::new(schema, json!({"type":"array"}), Arc::new(Fixture)).unwrap();
    let call = json!({"action":"ok"});
    assert_eq!(
        tool.present_call(&call),
        Some(json!({"name":"fixture","action":"ok"}))
    );
    let result = tool.execute(call, &context).await.unwrap();
    assert_eq!(result, json!([]));
    assert_eq!(tool.present_result(&result), Some(json!({"count":0})));
    assert!(tool.present_result(&Value::Null).is_none());
    for (input, code) in [
        (json!({}), "INVALID_ARGS"),
        (json!({"action":"unknown"}), "INVALID_ARGS"),
        (json!({"action":"malformed"}), "INVALID_TOOL_RESULT"),
        (json!({"action":"unavailable"}), "DRIVER_FAILED"),
    ] {
        assert_eq!(tool.execute(input, &context).await.unwrap_err().code, code);
    }
    context.cancellation.cancel();
    assert_eq!(
        tool.execute(json!({}), &context).await.unwrap_err().code,
        "ABORTED"
    );
}
