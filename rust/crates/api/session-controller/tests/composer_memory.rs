//! Memory-growth measurement harness for the production composer lane.
//!
//! Runs many sequential turns through the real `AgentTurnComposer` over a
//! fixture model (no network) and samples process RSS externally visible
//! through `ps`, printing one `memsample` line per checkpoint. The samples
//! are the evidence for the <150 MiB base/light-use memory budget and for
//! the absence of uncontrolled growth across turns.
//!
//! Run explicitly with:
//! `cargo test -p dsh-api-session-controller --test composer_memory -- --ignored --nocapture`
//!
//! Measured on macOS arm64 dev profile, 150 turns / 1201 committed events:
//! - composed baseline 7.8 MiB RSS, final 16.7-16.9 MiB (linear with the
//!   durable in-memory event log, which the oracle design retains per live
//!   session; macOS RSS includes allocator fragmentation high-water).
//! - session lifecycle reclamation (40 create/3-turn/dispose cycles): RSS
//!   plateaus at ~9.8 MiB after cycle 8 (7.1 MiB start), evidencing disposal
//!   reclaims per-session state with no uncontrolled cross-session growth.
//! - real-provider composer smoke (`composer_smoke.rs`, one NVIDIA NIM turn):
//!   ~11 MiB RSS peak. All figures are far below the 150 MiB budget.
//!
//! Budget decisions audited oracle-faithful: terminal scrollback byte/line
//! budgets (`terminal-bash`), bounded broadcast capacities, projection cache
//! write-behind with mandatory checkpoint points, and the gpui shell's
//! transcript residency limits (`apps/dsh-gpui/src/main.rs` row window with
//! `ResidencyLimits` item/byte budgets). In-process subscriber queues stay
//! unbounded only where the oracle's in-process queues are unbounded
//! (`u002/control.rs` documents this; dead senders are pruned on send).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use dsh_api_session_controller::units::u002::composer::{
    AgentTurnComposer, TurnCompositionServices,
};
use dsh_core::events::SESSION_FORMAT_VERSION;
use dsh_core::ids::SessionId;
use dsh_core::session_header::SessionHeader;
use dsh_core_agent::units::u031b::AgentOptions;
use dsh_core_agent::{LiveAgentRegistry, UserMessage};
use dsh_core_agent_loop::{
    Cancellation, Failure, FinishReason, ModelAdapter, ModelRequest, ModelRoute, ModelStream,
    PreparedModel, StreamChunk, TokenUsage,
};
use dsh_core_session::units::u023a::LiveSession;
use dsh_core_tools::units::u022a::ToolRegistry;
use dsh_prelude::async_trait;
use dsh_prelude::futures::stream;

fn rss_mib() -> Option<f64> {
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.trim().parse::<f64>().ok().map(|kib| kib / 1024.0)
}

struct FixtureModel;

#[async_trait]
impl ModelAdapter for FixtureModel {
    async fn prepare(
        &self,
        route: &ModelRoute,
        _signal: &Cancellation,
    ) -> Result<Box<dyn PreparedModel>, Failure> {
        Ok(Box::new(FixturePrepared(route.clone())))
    }
}

struct FixturePrepared(ModelRoute);

impl PreparedModel for FixturePrepared {
    fn route(&self) -> &ModelRoute {
        &self.0
    }

    fn stream(
        self: Box<Self>,
        _request: ModelRequest,
        _signal: Cancellation,
    ) -> Result<ModelStream, Failure> {
        let chunks = vec![
            Ok(StreamChunk::TextDelta {
                index: 0,
                text: "fixture reply".into(),
            }),
            Ok(StreamChunk::Usage {
                usage: TokenUsage {
                    input_tokens: 1,
                    output_tokens: 1,
                    total_tokens: Some(2),
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    reasoning_tokens: None,
                },
            }),
            Ok(StreamChunk::Finish {
                reason: FinishReason::Stop,
                replay_state: None,
            }),
        ];
        Ok(Box::pin(stream::iter(chunks)))
    }
}

const TURNS: usize = 150;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "memory measurement harness; run explicitly"]
async fn composer_turn_memory_growth_profile() {
    let header = SessionHeader {
        version: SESSION_FORMAT_VERSION,
        id: SessionId::from("composer-memory-profile"),
        created_at: 1,
        is_seeded: false,
        cwd: Some("/tmp".into()),
        parent_session: None,
        origin: None,
        delegation_depth: None,
        agent_preset: None,
    };
    let session = LiveSession::new(header, Vec::new()).unwrap();
    let registry = LiveAgentRegistry::new();
    let agent = registry
        .activate(
            session,
            AgentOptions {
                provider: Some("fixture".into()),
                model: Some("fixture-model".into()),
                reasoning_effort: None,
                max_tokens: None,
            },
        )
        .unwrap();
    let composer = AgentTurnComposer::install(
        agent.clone(),
        TurnCompositionServices::new(Arc::new(FixtureModel), Arc::new(ToolRegistry::new())),
    );

    let composed = rss_mib();
    println!("memsample composed mib={composed:?}");

    let turn_ends = Arc::new(AtomicUsize::new(0));
    let observer_count = turn_ends.clone();
    let observer_id = agent.session().observe(Arc::new(move |event| {
        if event.kind == "turn/end" {
            observer_count.fetch_add(1, Ordering::SeqCst);
        }
    }));
    let started = Instant::now();
    for turn in 0..TURNS {
        agent
            .followup(UserMessage::new_text(
                &format!("turn {turn}"),
                "memory-probe",
            ))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if turn_ends.load(Ordering::SeqCst) > turn {
                break;
            }
            if Instant::now() > deadline {
                panic!("turn {turn} did not settle");
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        if turn % 25 == 24 {
            let events = agent.events().len();
            println!(
                "memsample turn={} events={} mib={:?}",
                turn + 1,
                events,
                rss_mib()
            );
        }
    }
    assert_eq!(composer.last_error(), None);
    agent.session().unobserve(observer_id);
    println!(
        "memsample final events={} mib={:?} elapsed_ms={}",
        agent.events().len(),
        rss_mib(),
        started.elapsed().as_millis()
    );
}

const LIFECYCLES: usize = 40;

/// Session-lifecycle reclamation probe: base/light use means sessions are
/// created, run a few turns and disposed. RSS that keeps climbing across
/// disposed sessions is uncontrolled growth; a plateau means disposal
/// reclaims the per-session live state.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "memory measurement harness; run explicitly"]
async fn composer_session_lifecycle_reclamation_profile() {
    let registry = LiveAgentRegistry::new();
    println!("memsample-lifecycle start mib={:?}", rss_mib());
    for cycle in 0..LIFECYCLES {
        let id = SessionId::from(format!("composer-memory-lifecycle-{cycle}"));
        let header = SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: id.clone(),
            created_at: 1,
            is_seeded: false,
            cwd: Some("/tmp".into()),
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        };
        let session = LiveSession::new(header, Vec::new()).unwrap();
        let agent = registry
            .activate(
                session,
                AgentOptions {
                    provider: Some("fixture".into()),
                    model: Some("fixture-model".into()),
                    reasoning_effort: None,
                    max_tokens: None,
                },
            )
            .unwrap();
        let composer = AgentTurnComposer::install(
            agent.clone(),
            TurnCompositionServices::new(Arc::new(FixtureModel), Arc::new(ToolRegistry::new())),
        );
        let turn_ends = Arc::new(AtomicUsize::new(0));
        let observer_count = turn_ends.clone();
        let observer_id = agent.session().observe(Arc::new(move |event| {
            if event.kind == "turn/end" {
                observer_count.fetch_add(1, Ordering::SeqCst);
            }
        }));
        for turn in 0..3 {
            agent
                .followup(UserMessage::new_text("lifecycle probe", "memory-probe"))
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            while turn_ends.load(Ordering::SeqCst) <= turn {
                if Instant::now() > deadline {
                    panic!("lifecycle turn did not settle");
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        assert_eq!(composer.last_error(), None);
        agent.session().unobserve(observer_id);
        registry.dispose(&id);
        drop(agent);
        if cycle % 8 == 7 {
            println!(
                "memsample-lifecycle cycle={} mib={:?}",
                cycle + 1,
                rss_mib()
            );
        }
    }
    println!("memsample-lifecycle final mib={:?}", rss_mib());
}
