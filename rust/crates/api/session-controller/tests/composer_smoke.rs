//! Real end-to-end smoke for the production composer lane.
//!
//! Run explicitly with:
//! `NVIDIA_NIM_API_KEY=... cargo test -p dsh-api-session-controller --test composer_smoke -- --ignored --nocapture`

use std::sync::Arc;
use std::time::{Duration, Instant};

use dsh_api_session_controller::units::u002::composer::{
    AgentTurnComposer, TurnCompositionServices,
};
use dsh_core::events::SESSION_FORMAT_VERSION;
use dsh_core::ids::SessionId;
use dsh_core::session_header::SessionHeader;
use dsh_core_agent::units::u031b::AgentOptions;
use dsh_core_agent::{LiveAgentRegistry, UserMessage};
use dsh_core_session::units::u023a::LiveSession;
use dsh_core_tools::units::u022a::ToolRegistry;
use dsh_prelude::serde_json::Value;

fn header() -> SessionHeader {
    SessionHeader {
        version: SESSION_FORMAT_VERSION,
        id: SessionId::from("composer-nim-smoke"),
        created_at: 1,
        is_seeded: false,
        cwd: Some("/tmp".into()),
        parent_session: None,
        origin: None,
        delegation_depth: None,
        agent_preset: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a real NVIDIA_NIM_API_KEY and network access"]
async fn nvidia_nim_openai_completions_turn_smoke() {
    assert!(
        std::env::var("NVIDIA_NIM_API_KEY").is_ok(),
        "NVIDIA_NIM_API_KEY is required for this real-provider smoke"
    );
    let session = LiveSession::new(header(), Vec::new()).expect("valid empty session");
    let registry = LiveAgentRegistry::new();
    let agent = registry
        .activate(
            session,
            AgentOptions {
                provider: Some("nvidia-nim".into()),
                model: Some("nvidia/nemotron-3.5-bolt-e4b".into()),
                reasoning_effort: None,
                max_tokens: Some(256),
            },
        )
        .expect("activate live agent");
    let services = TurnCompositionServices::nvidia_nim_smoke(Arc::new(ToolRegistry::new()));
    let composer = AgentTurnComposer::install(agent.clone(), services);
    agent
        .followup(UserMessage::new_text(
            "Reply with exactly one short sentence describing what you are.",
            "rpc",
        ))
        .expect("admit prompt");

    let deadline = Instant::now() + Duration::from_secs(90);
    let mut settled = false;
    while Instant::now() < deadline {
        if agent.events().iter().any(|event| event.kind == "turn/end") {
            settled = true;
            break;
        }
        if let Some(error) = composer.last_error() {
            panic!("turn composition failed before settlement: {error}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(settled, "turn did not settle within 90 seconds");

    let assistant = agent
        .events()
        .into_iter()
        .find(|event| event.kind == "assistant/message")
        .expect("durable assistant message");
    let text = assistant
        .data
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect::<String>();
    println!(
        "events: {:?}",
        agent
            .events()
            .iter()
            .map(|event| event.kind.as_str())
            .collect::<Vec<_>>()
    );
    println!("streamed content: {text}");
    println!(
        "usage: {}",
        assistant.data.get("usage").cloned().unwrap_or(Value::Null)
    );
    assert!(!text.trim().is_empty(), "model produced visible text");
    assert!(
        assistant.data.get("usage").is_some(),
        "provider usage accounting was not committed"
    );
    assert_eq!(composer.last_error(), None);
}
