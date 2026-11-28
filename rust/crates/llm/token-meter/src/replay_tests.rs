//! Focused replay tests: drive the three token-meter projection units
//! through `ProjectionRegistry` over one realistic session log, mirroring the
//! oracle's replay scenarios in
//! `packages/llm/token-meter/tests/token-usage-projection.spec.ts` and
//! `context-breakdown-projection.spec.ts`.
//!
//! The oracle replays through a live Session and cordis plugin wiring; the
//! Rust registry exposes the same fold surface explicitly, so these tests
//! replay committed logs through `drive` and read consistent cuts through
//! `snapshot`.

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use dsh_session_session_projection::units::u038a::{
        ProjectionEvent, ProjectionRegistry, SessionLogOffset, SessionView,
    };
    use serde_json::{Value, json};

    use crate::breakdown_projection::context_breakdown_projection_definition;
    use crate::estimate::estimate_message;
    use crate::pressure_projection::context_pressure_projection_definition;
    use crate::usage_projection::token_usage_projection_definition;

    struct MemorySession {
        key: String,
        events: StdMutex<Vec<ProjectionEvent>>,
    }

    impl MemorySession {
        fn new() -> Self {
            Self {
                key: "replay-session".to_owned(),
                events: StdMutex::new(Vec::new()),
            }
        }

        fn push(&self, kind: &str, data: Value, surface_op: Option<Value>) -> ProjectionEvent {
            let mut events = self.events.lock().unwrap();
            let event = ProjectionEvent {
                kind: kind.to_owned(),
                seq: events.len() as u64,
                time: events.len() as i64,
                data,
                surface_op,
            };
            events.push(event.clone());
            event
        }
    }

    impl SessionView for MemorySession {
        fn session_key(&self) -> &str {
            &self.key
        }
        fn header(&self) -> Value {
            json!({ "version": 7, "id": self.key, "createdAt": 0, "isSeeded": false })
        }
        fn inherited_event_count(&self) -> SessionLogOffset {
            0
        }
        fn seq(&self) -> SessionLogOffset {
            self.events.lock().unwrap().len() as u64
        }
        fn event_at(&self, seq: u64) -> Option<ProjectionEvent> {
            self.events.lock().unwrap().get(seq as usize).cloned()
        }
        fn snapshot_events(
            &self,
            start: SessionLogOffset,
            end: SessionLogOffset,
        ) -> Vec<ProjectionEvent> {
            let events = self.events.lock().unwrap();
            events[start as usize..end.min(events.len() as u64) as usize].to_vec()
        }
    }

    /// Registration handles are RAII: dropping one unregisters the unit, so
    /// the harness keeps them alive for the test's duration.
    struct Handles {
        _usage: dsh_session_session_projection::units::u038a::ProjectionHandle,
        _pressure: dsh_session_session_projection::units::u038a::ProjectionHandle,
        _breakdown: dsh_session_session_projection::units::u038a::ProjectionHandle,
    }

    fn harness() -> (ProjectionRegistry, MemorySession, Handles) {
        let registry = ProjectionRegistry::new();
        let handles = Handles {
            _usage: registry
                .register(token_usage_projection_definition())
                .expect("tokenUsage registers"),
            _pressure: registry
                .register(context_pressure_projection_definition())
                .expect("contextPressure registers"),
            _breakdown: registry
                .register(context_breakdown_projection_definition())
                .expect("contextBreakdown registers"),
        };
        (registry, MemorySession::new(), handles)
    }

    fn user_data(text: &str) -> Value {
        json!({
            "role": "user",
            "content": [{ "type": "text", "text": text }],
            "source": { "kind": "user" },
        })
    }

    fn append_user(session: &MemorySession, text: &str) -> u64 {
        session
            .push("user/message", user_data(text), Some(json!("append")))
            .seq
    }

    fn append_system(session: &MemorySession, text: &str) -> u64 {
        session
            .push(
                "system/message",
                json!({
                    "turn": 1,
                    "step": 1,
                    "message": {
                        "role": "system",
                        "content": [{ "type": "text", "text": text }],
                        "source": { "kind": "system-prompt" },
                    },
                }),
                Some(json!("append")),
            )
            .seq
    }

    fn append_assistant(session: &MemorySession, text: &str, input: u64, output: u64) -> u64 {
        session
            .push(
                "assistant/message",
                json!({
                    "stream": [],
                    "turn": 1,
                    "step": 1,
                    "message": {
                        "role": "assistant",
                        "content": [{ "type": "text", "text": text }],
                        "source": { "kind": "model", "provider": "mock", "model": "mock" },
                    },
                    "usage": { "inputTokens": input, "outputTokens": output },
                }),
                Some(json!("append")),
            )
            .seq
    }

    fn drive(registry: &ProjectionRegistry, session: &MemorySession, event: &ProjectionEvent) {
        registry.drive(session, event).expect("drive succeeds");
    }

    fn drive_all(registry: &ProjectionRegistry, session: &MemorySession) {
        let events = session.events.lock().unwrap().clone();
        for event in events {
            drive(registry, session, &event);
        }
    }

    fn snapshot(registry: &ProjectionRegistry, session: &MemorySession) -> Value {
        let snapshot = registry.snapshot(session, None).expect("snapshot");
        serde_json::to_value(snapshot.values).unwrap()
    }

    /// Replay of the oracle journey: system prompt, user question, assistant
    /// answer with provider usage, then a metered compaction that shadows the
    /// whole span — exercising all three projection units over one log.
    #[test]
    fn full_turn_replay_with_metered_compaction() {
        let (registry, session, _handles) = harness();
        let head = append_system(&session, "You are terse.");
        assert_eq!(head, 0);
        let question = append_user(&session, "a first question worth a few tokens");
        let answer = append_assistant(&session, "an answer of some length", 900, 20);
        drive_all(&registry, &session);
        let values = snapshot(&registry, &session);

        // tokenUsage: the whole-value usage of the assistant settlement.
        assert_eq!(
            values.get("tokenUsage"),
            Some(&json!({
                "uncachedInputTokens": 900,
                "outputTokens": 20,
                "cacheReadTokens": 0,
                "cacheWriteTokens": 0,
            }))
        );

        // contextPressure: the 900 anchor plus the surface movement since.
        let pressure = values.get("contextPressure").unwrap();
        assert_eq!(pressure.get("pressureTokens"), Some(&json!(900)));
        let projected = pressure.get("projectedTokens").unwrap().as_u64().unwrap();
        assert!(projected > 900);
        assert!(pressure.get("contextWindow").is_none());

        // contextBreakdown: system + messages partition the surface.
        let breakdown = values.get("contextBreakdown").unwrap().clone();
        assert_eq!(breakdown.get("systemTokens"), Some(&json!(8)));
        let message_tokens = breakdown.get("messageTokens").unwrap().as_u64().unwrap();
        assert!(message_tokens > 0);

        // Compaction shadows question+answer exactly the way compaction-basic
        // meters it: the shadow price is the surface total of the span.
        let question_price = estimate_message(&user_data("a first question worth a few tokens"));
        let answer_price = estimate_message(&json!({
            "role": "assistant",
            "content": [{ "type": "text", "text": "an answer of some length" }],
        }));
        let shadowed = question_price + answer_price;
        let meter = session.push(
            "compaction/summary",
            json!({
                "shadowedRange": { "start": question, "end": answer },
                "shadowedSeqs": [question, answer],
                "shadowedTokenCount": shadowed,
            }),
            None,
        );
        drive(&registry, &session, &meter);
        let summary_text = "summary";
        let replacement = session.push(
            "user/message",
            user_data(summary_text),
            Some(json!({ "op": "replace", "startSeq": question, "endSeq": answer })),
        );
        drive(&registry, &session, &replacement);

        let values = snapshot(&registry, &session);
        let pressure = values.get("contextPressure").unwrap();
        // Compaction reports no usage: pressure holds, projection shrinks.
        assert_eq!(pressure.get("pressureTokens"), Some(&json!(900)));
        assert!(
            pressure.get("projectedTokens").unwrap().as_u64().unwrap() < projected,
            "compaction must shrink the projection",
        );
        let breakdown = values.get("contextBreakdown").unwrap();
        // The head system prompt survives; the compacted span collapses to
        // the summary's own price.
        assert_eq!(breakdown.get("systemTokens"), Some(&json!(8)));
        assert_eq!(
            breakdown.get("messageTokens"),
            Some(&json!(estimate_message(&user_data(summary_text))))
        );
    }

    /// Late registration replays the committed log from seq 0 and reaches
    /// the same values as a live-driven registry.
    #[test]
    fn late_registration_replays_identically() {
        let (live_registry, session, _handles) = harness();
        append_system(&session, "head");
        append_user(&session, "question text here");
        append_assistant(&session, "answer text", 100, 5);
        drive_all(&live_registry, &session);
        let live = snapshot(&live_registry, &session);

        // A fresh registry registering after the log is complete folds the
        // same prefix lazily.
        let late_registry = ProjectionRegistry::new();
        let _late_handles = (
            late_registry
                .register(token_usage_projection_definition())
                .expect("tokenUsage registers"),
            late_registry
                .register(context_pressure_projection_definition())
                .expect("contextPressure registers"),
            late_registry
                .register(context_breakdown_projection_definition())
                .expect("contextBreakdown registers"),
        );
        let replayed = snapshot(&late_registry, &session);
        assert_eq!(live, replayed);
    }

    /// The checkpoint round trip: the registry's persisted rows carry the
    /// oracle's versions and re-validate through `view_checkpoint`.
    #[test]
    fn checkpoint_rows_carry_oracle_versions() {
        let (registry, session, _handles) = harness();
        append_system(&session, "head");
        append_user(&session, "abcd");
        append_assistant(&session, "answer", 42, 2);
        drive_all(&registry, &session);
        let checkpoint = registry.checkpoint(&session).expect("checkpoint");
        assert_eq!(checkpoint["tokenUsage"].ver, 2);
        assert_eq!(checkpoint["contextPressure"].ver, 6);
        assert_eq!(checkpoint["contextBreakdown"].ver, 7);
        let views = registry
            .view_checkpoint(&checkpoint, None)
            .expect("views validate");
        assert_eq!(
            views.get("tokenUsage"),
            Some(&json!({
                "uncachedInputTokens": 42,
                "outputTokens": 2,
                "cacheReadTokens": 0,
                "cacheWriteTokens": 0,
            }))
        );
        assert!(views.contains_key("contextPressure"));
        assert_eq!(
            views.get("contextBreakdown").unwrap().get("systemTokens"),
            Some(&json!(5))
        );
    }
}
