//! Source-side CDP capability declarations, rejection text, and Client stack parsing.

use regex::Regex;
use std::sync::OnceLock;

use crate::units::u046a::cdp::{ClientRuntimeCommand, RuntimeCallFrame, RuntimeStackTrace};
use crate::units::u046a::ids::RuntimeScriptKey;
use crate::units::u046a::protocol::InspectorSourceCapability;

/// Fallback name for an untitled Client realm in the debugging protocol.
pub const UNTITLED_CLIENT_LABEL: &str = "Client";
/// Stable explanation used for Host bridge rejections.
pub const HOST_CDP_BRIDGE_REASON: &str =
    "Host Runtime is attached directly from the Inspector Worker";

/// Browser-side Runtime execution capability.
pub fn client_runtime_bridge_capability(origin: &str) -> InspectorSourceCapability {
    InspectorSourceCapability::ClientRuntime {
        origin: origin.to_owned(),
    }
}

/// Browser-side Console observation capability.
pub fn client_console_bridge_capability() -> InspectorSourceCapability {
    InspectorSourceCapability::ClientConsole
}

/// Browser-side source access when the built Client bundle is available.
pub fn client_sources_bridge_capability(available: bool) -> Option<InspectorSourceCapability> {
    available.then_some(InspectorSourceCapability::ClientSources)
}

/// Client active debugging is not exposed by the source bridge.
pub fn client_debugger_bridge_capability() -> Option<InspectorSourceCapability> {
    None
}

/// Client CPU profiling is not exposed by the source bridge.
pub fn client_profiler_bridge_capability() -> Option<InspectorSourceCapability> {
    None
}

/// Client heap profiling is not exposed by the source bridge.
pub fn client_heap_profiler_bridge_capability() -> Option<InspectorSourceCapability> {
    None
}

/// Describe Client operations that require Worker-to-page bridge messages.
pub fn client_bridge_capabilities(
    origin: &str,
    has_sources: bool,
) -> Vec<InspectorSourceCapability> {
    [
        Some(client_runtime_bridge_capability(origin)),
        Some(client_console_bridge_capability()),
        client_sources_bridge_capability(has_sources),
        client_debugger_bridge_capability(),
        client_profiler_bridge_capability(),
        client_heap_profiler_bridge_capability(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Host Runtime transport ownership: Worker attaches to Host V8 directly.
pub fn host_runtime_bridge_capability(_origin: &str) -> Option<InspectorSourceCapability> {
    None
}

/// Host Console transport ownership: Worker attaches to Host V8 directly.
pub fn host_console_bridge_capability() -> Option<InspectorSourceCapability> {
    None
}

/// Host Sources transport ownership: Worker attaches to Host V8 directly.
pub fn host_sources_bridge_capability(_available: bool) -> Option<InspectorSourceCapability> {
    None
}

/// Host debugging transport ownership: Worker attaches to Host V8 directly.
pub fn host_debugger_bridge_capability() -> Option<InspectorSourceCapability> {
    None
}

/// Host CPU profiling transport ownership.
pub fn host_profiler_bridge_capability() -> Option<InspectorSourceCapability> {
    None
}

/// Host heap profiling transport ownership.
pub fn host_heap_profiler_bridge_capability() -> Option<InspectorSourceCapability> {
    None
}

/// Collect Host source-bridge capabilities: none, by design.
pub fn host_bridge_capabilities(
    _origin: &str,
    _has_sources: bool,
) -> Vec<InspectorSourceCapability> {
    Vec::new()
}

/// Explicit failure for Client-style CDP bridge commands misrouted to the Host.
pub fn host_cdp_bridge_unavailable_message(operation: &str) -> String {
    format!(
        "inspector protocol: {operation} cannot use the Host source bridge; {HOST_CDP_BRIDGE_REASON}"
    )
}

/// Reject an object operation that must use the Worker-owned native inspector session.
pub fn reject_object_bridge_operation(operation: &str) -> ! {
    panic!("{}", host_cdp_bridge_unavailable_message(operation))
}

/// Reject a property request that must use the Worker-owned native inspector session.
pub fn reject_property_bridge_operation() -> ! {
    reject_object_bridge_operation("client-runtime/get-properties")
}

/// Reject a Client Runtime command that was routed to the Host source.
pub fn reject_runtime_bridge_command(command: &ClientRuntimeCommand) -> ! {
    match command {
        ClientRuntimeCommand::GetProperties { .. } => reject_property_bridge_operation(),
        ClientRuntimeCommand::ReleaseObject { .. } => {
            reject_object_bridge_operation("client-runtime/release-object")
        }
        ClientRuntimeCommand::ReleaseObjectGroup { .. } => {
            reject_object_bridge_operation("client-runtime/release-object-group")
        }
        ClientRuntimeCommand::Evaluate { .. } => {
            panic!(
                "{}",
                host_cdp_bridge_unavailable_message("client-runtime/evaluate")
            )
        }
        ClientRuntimeCommand::CallFunction { .. } => {
            panic!(
                "{}",
                host_cdp_bridge_unavailable_message("client-runtime/call-function")
            )
        }
        ClientRuntimeCommand::AwaitPromise { .. } => {
            panic!(
                "{}",
                host_cdp_bridge_unavailable_message("client-runtime/await-promise")
            )
        }
        ClientRuntimeCommand::GlobalLexicalScopeNames => panic!(
            "{}",
            host_cdp_bridge_unavailable_message("client-runtime/global-lexical-scope-names")
        ),
    }
}

/// Reject a Client Console control frame that was routed to the Host source.
pub fn reject_console_bridge_command(operation: &str) -> ! {
    panic!("inspector protocol: {operation} cannot use the Host source bridge")
}

/// Reject a Client Sources request that was routed to the Host source.
pub fn reject_sources_bridge_command() -> ! {
    panic!("inspector protocol: Client Sources cannot use the Host source bridge")
}

/// Failure returned through the typed Client Runtime error outcome.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClientRuntimeExecutionError {
    pub code: crate::units::u046a::cdp::ClientRuntimeErrorCode,
    pub message: String,
}

impl ClientRuntimeExecutionError {
    pub fn new(
        code: crate::units::u046a::cdp::ClientRuntimeErrorCode,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Resolve a browser stack-frame URL to a Client catalog script key.
pub type ClientScriptKeyResolver<'a> = dyn Fn(&str) -> Option<RuntimeScriptKey> + Send + Sync + 'a;

fn no_script(_: &str) -> Option<RuntimeScriptKey> {
    None
}

/// Parse the stack attached to an uncaught Client value when available.
///
/// Rust has no dynamic JS object reflection at this boundary; callers pass the value's
/// `stack` string when one was safely observed. This keeps getter failure semantics at the
/// browser adapter rather than silently manufacturing a stack.
pub fn client_error_stack(
    stack: Option<&str>,
    resolve_script: Option<&ClientScriptKeyResolver<'_>>,
) -> Option<RuntimeStackTrace> {
    parse_client_stack(stack, resolve_script, 0)
}

/// Parse V8- and Firefox-style textual frames into the common stack model.
pub fn parse_client_stack(
    stack: Option<&str>,
    resolve_script: Option<&ClientScriptKeyResolver<'_>>,
    skip_frames: usize,
) -> Option<RuntimeStackTrace> {
    let stack = stack?;
    let resolver = resolve_script.unwrap_or(&no_script);
    let mut frames = Vec::new();
    for line in stack.split('\n') {
        if let Some(frame) = parse_frame(line, resolver) {
            frames.push(frame);
        }
    }
    let call_frames: Vec<_> = frames.into_iter().skip(skip_frames).collect();
    (!call_frames.is_empty()).then_some(RuntimeStackTrace {
        description: None,
        call_frames,
        parent: None,
    })
}

fn parse_frame(
    line: &str,
    resolve_script: &ClientScriptKeyResolver<'_>,
) -> Option<RuntimeCallFrame> {
    static CHROME: OnceLock<Regex> = OnceLock::new();
    static FIREFOX: OnceLock<Regex> = OnceLock::new();
    let chrome = CHROME.get_or_init(|| {
        Regex::new(r"^\s*at\s+(?:(.*?)\s+\()?(.+):(\d+):(\d+)\)?$")
            .expect("valid Chrome stack regex")
    });
    let firefox = FIREFOX.get_or_init(|| {
        Regex::new(r"^(.*?)@(.+):(\d+):(\d+)$").expect("valid Firefox stack regex")
    });
    let captures = chrome.captures(line).or_else(|| firefox.captures(line))?;
    let function_name = captures
        .get(1)
        .map_or("", |capture| capture.as_str())
        .to_owned();
    let url = captures.get(2)?.as_str().to_owned();
    let line_number = captures
        .get(3)?
        .as_str()
        .parse::<u64>()
        .ok()?
        .checked_sub(1)?;
    let column_number = captures
        .get(4)?
        .as_str()
        .parse::<u64>()
        .ok()?
        .checked_sub(1)?;
    Some(RuntimeCallFrame {
        function_name,
        script_key: resolve_script(&url),
        url,
        line_number,
        column_number,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chrome_and_firefox_frames() {
        let trace = parse_client_stack(
            Some("Error\n    at apply (https://app.test/client.js:2:5)\nnext@https://app.test/other.js:3:7"),
            None,
            0,
        )
        .unwrap();
        assert_eq!(trace.call_frames.len(), 2);
        assert_eq!(trace.call_frames[0].function_name, "apply");
        assert_eq!(trace.call_frames[0].line_number, 1);
        assert_eq!(trace.call_frames[1].column_number, 6);
    }

    #[test]
    fn skips_observer_frames_and_drops_empty_results() {
        let trace = parse_client_stack(Some("at a (x:1:1)\nat b (x:2:2)"), None, 1).unwrap();
        assert_eq!(trace.call_frames.len(), 1);
        assert_eq!(trace.call_frames[0].function_name, "b");
        assert!(parse_client_stack(Some("at a (x:1:1)"), None, 1).is_none());
    }

    #[test]
    fn capabilities_match_source_faces() {
        let client = client_bridge_capabilities("https://client.test", true);
        assert_eq!(client.len(), 3);
        assert!(host_bridge_capabilities("https://host.test", true).is_empty());
    }
}
