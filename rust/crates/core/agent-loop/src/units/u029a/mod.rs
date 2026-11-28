//! Agent loop unit u029a: durable inbox splice semantics, runtime-context
//! snapshot projection, assistant-attempt stream framing/assembly, scheduler
//! constants, and the pure agent/config helpers of
//! `packages/core/agent-loop/src/{agent,assistant-stream,constants,inbox,index,runtime-context}.ts`.

pub mod agent;
pub mod assistant_stream;
pub mod inbox;
pub mod runtime_context;

pub use agent::{
    AgentOptionsError, ConfiguredAgentIdentity, ConfiguredAgentsError, LauncherIdentityApplication,
    MAX_SAFE_INTEGER, apply_launcher_identity, assert_agent_max_tokens, request_proposal,
    validate_configured_agents,
};
pub use assistant_stream::{
    AssistantStreamAccumulator, AssistantStreamAttempt, AssistantStreamRecord, BlockAssembler,
};
pub use inbox::{
    ClaimedBatch, InboxError, InboxLane, InboxMessage, InboxMutation, InboxProjectionError,
    InboxSpliceEvent, InboxState, InboxTarget, PendingMessage, ReactLoopInbox, apply_inbox_splice,
    fold_inbox_history,
};
pub use runtime_context::{
    ContextSnapshotSection, ProjectedReminder, RUNTIME_CONTEXT_CLEARED, RuntimeContextProjection,
    escape_system_reminder_text, runtime_context_snapshot_text,
};

/// Default maximum in-flight parallel-safe calls per agent step
/// (`constants.ts`: `DEFAULT_MAX_PARALLEL_TOOL_CALLS`).
pub const DEFAULT_MAX_PARALLEL_TOOL_CALLS: usize = 10;

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn message(id: &str, text: &str) -> PendingMessage {
        PendingMessage::new(json!({
            "id": id,
            "content": [{ "type": "text", "text": text }],
            "source": { "kind": "user" },
        }))
        .unwrap()
    }

    fn sections(text: &str) -> Vec<ContextSnapshotSection> {
        vec![ContextSnapshotSection {
            name: "sandbox:policy".into(),
            text: text.into(),
        }]
    }

    #[test]
    fn splice_normalizes_nan_negative_and_infinity_coordinates() {
        let mut inbox = ReactLoopInbox::new();
        let first = message("m1", "first");
        let second = message("m2", "second");
        let prefixed = message("m3", "prefixed");

        inbox
            .splice(
                InboxTarget::NextTurn,
                f64::NAN,
                f64::NAN,
                vec![first.clone(), second.clone()],
            )
            .unwrap();
        assert_eq!(inbox.next_turn(), &[first.clone(), second.clone()]);
        // Negative start counts back from the end; removal returns the removed.
        let effect = inbox
            .splice(InboxTarget::NextTurn, -1.0, 1.0, Vec::new())
            .unwrap();
        assert_eq!(effect.removed, vec![second.clone()]);
        assert_eq!(effect.discarded, vec![second.clone()]);
        assert_eq!(effect.event.as_ref().unwrap().start, 1);
        assert_eq!(effect.event.as_ref().unwrap().removed_count, 1);
        inbox
            .prepend(InboxTarget::NextTurn, prefixed.clone())
            .unwrap();
        assert_eq!(inbox.next_turn(), &[prefixed, first.clone()]);
        assert!(inbox.remove(second.id()).is_ok_and(|e| e.is_none()));
        // Duplicate identities across lanes are rejected with the exact message.
        let err = inbox
            .append(InboxTarget::NextStep, first.clone())
            .unwrap_err();
        assert_eq!(err.to_string(), "message \"m1\" is already pending");
        // Infinity appends at the end, as the driver relies on in `send`.
        let late = message("m4", "late");
        inbox
            .splice(
                InboxTarget::NextTurn,
                f64::INFINITY,
                0.0,
                vec![late.clone()],
            )
            .unwrap();
        assert_eq!(inbox.next_turn().last(), Some(&late));
    }

    #[test]
    fn no_op_splice_commits_no_event() {
        let mut inbox = ReactLoopInbox::new();
        let effect = inbox
            .splice(InboxTarget::NextTurn, 0.0, 0.0, Vec::new())
            .unwrap();
        assert!(effect.event.is_none());
        assert!(effect.removed.is_empty());
    }

    #[test]
    fn replace_remove_and_clear_follow_oracle_order() {
        let mut inbox = ReactLoopInbox::new();
        let original = message("o", "original");
        let step = message("s", "step");
        let replacement = message("r", "replacement");
        inbox
            .append(InboxTarget::NextTurn, original.clone())
            .unwrap();
        inbox.append(InboxTarget::NextStep, step.clone()).unwrap();

        assert!(
            inbox
                .replace("missing", replacement.clone())
                .unwrap()
                .is_none()
        );
        let effect = inbox.replace("o", replacement.clone()).unwrap().unwrap();
        assert_eq!(effect.discarded, vec![original.clone()]);
        assert_eq!(effect.inserted, vec![replacement.clone()]);
        assert!(inbox.remove("s").unwrap().is_some());

        // Re-adding then clearing discards next-step before next-turn.
        inbox.append(InboxTarget::NextStep, step.clone()).unwrap();
        let effects = inbox.clear();
        assert_eq!(effects.len(), 2);
        assert_eq!(
            effects[0].event.as_ref().unwrap().target,
            InboxTarget::NextStep
        );
        assert_eq!(
            effects[0].event.as_ref().unwrap().outcome.as_deref(),
            Some("canceled")
        );
        assert_eq!(
            effects[1].event.as_ref().unwrap().target,
            InboxTarget::NextTurn
        );
        assert!(inbox.next_turn().is_empty() && inbox.next_step().is_empty());
        // A repeated clear is a no-op pair with no events.
        assert!(inbox.clear().iter().all(|e| e.event.is_none()));
    }

    #[test]
    fn claim_drains_next_step_then_one_turn_message() {
        let mut inbox = ReactLoopInbox::new();
        let s1 = message("s1", "steer");
        let t1 = message("t1", "turn1");
        let t2 = message("t2", "turn2");
        inbox.append(InboxTarget::NextTurn, t1.clone()).unwrap();
        inbox.append(InboxTarget::NextTurn, t2.clone()).unwrap();
        inbox.append(InboxTarget::NextStep, s1.clone()).unwrap();

        let batch = inbox.claim(InboxTarget::NextTurn, 3).unwrap();
        assert_eq!(batch.claimed, vec![s1.clone(), t1.clone()]);
        assert_eq!(batch.claims.len(), 2);
        assert!(batch.claims.iter().all(|(_, turn)| *turn == 3));
        // Claims never discard and never carry the canceled outcome.
        assert!(batch.effects.iter().all(|e| e.discarded.is_empty()));
        assert!(
            batch
                .effects
                .iter()
                .all(|e| { e.event.as_ref().is_none_or(|event| event.outcome.is_none()) })
        );
        assert_eq!(inbox.next_turn(), &[t2.clone()]);

        // A next-step claim leaves queued turns untouched.
        inbox.append(InboxTarget::NextStep, s1.clone()).unwrap();
        let batch = inbox.claim(InboxTarget::NextStep, 3).unwrap();
        assert_eq!(batch.claimed, vec![s1]);
        assert_eq!(inbox.next_turn().len(), 1);
    }

    #[test]
    fn fold_rejects_out_of_range_and_duplicates_with_exact_messages() {
        let pending = message("m1", "duplicate");
        let splice = InboxSpliceEvent {
            target: InboxTarget::NextTurn,
            start: 0,
            removed_count: 1,
            inserted: Vec::new(),
            outcome: None,
        };
        let err = apply_inbox_splice(&InboxState::default(), &splice, 0).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid persisted inbox splice at session seq 0"
        );
        assert_eq!(err.cause.to_string(), "invalid inbox splice");

        let insert = InboxSpliceEvent {
            target: InboxTarget::NextTurn,
            start: 0,
            removed_count: 0,
            inserted: vec![pending.clone()],
            outcome: None,
        };
        let state = apply_inbox_splice(&InboxState::default(), &insert, 0).unwrap();
        let duplicate = InboxSpliceEvent {
            target: InboxTarget::NextStep,
            inserted: vec![pending.clone()],
            ..insert.clone()
        };
        let err = apply_inbox_splice(&state, &duplicate, 1).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid persisted inbox splice at session seq 1"
        );
        assert_eq!(err.cause.to_string(), "message \"m1\" is already pending");

        // A valid history folds losslessly.
        let state = fold_inbox_history([(0, &insert)]).unwrap();
        assert_eq!(state.next_turn, vec![pending]);
    }

    #[test]
    fn splice_event_serializes_with_kebab_target_and_sparse_fields() {
        let pending = message("m1", "x");
        let event = InboxSpliceEvent {
            target: InboxTarget::NextStep,
            start: 0,
            removed_count: 0,
            inserted: vec![pending],
            outcome: None,
        };
        let wire = dsh_prelude::serde_json::to_value(&event).unwrap();
        assert_eq!(wire["target"], json!("next-step"));
        assert!(wire.get("removedCount").is_none());
        assert!(wire.get("outcome").is_none());
    }

    #[test]
    fn runtime_context_dedupes_and_escapes_exactly() {
        let mut projection = RuntimeContextProjection::new();
        assert!(projection.project(&[]).is_none());
        let first = projection.project(&sections("retained")).unwrap();
        assert_eq!(
            first.text,
            "<system-reminder>\nThe following information describes your current session:\n\nretained\n</system-reminder>"
        );
        // Uncommitted proposals do not advance committed state: repeating the
        // proposal still yields the introductory reminder.
        assert_eq!(
            projection.project(&sections("retained")).unwrap().text,
            first.text
        );
        projection.observe_committed(0, Some(sections("retained")));
        assert!(projection.project(&sections("retained")).is_none());

        let next = projection.project(&sections("next")).unwrap();
        assert_eq!(
            next.text,
            "<system-reminder>\nThe following information describes your current session. It replaces earlier versions of this context, including any retained in conversation summaries.\n\nnext\n</system-reminder>"
        );
        projection.observe_committed(1, Some(sections("next")));
        let cleared = projection.project(&[]).unwrap();
        assert_eq!(cleared.text, RUNTIME_CONTEXT_CLEARED);
        assert!(cleared.sections.is_empty());
    }

    #[test]
    fn runtime_context_replacement_forces_reissue_with_override_wording() {
        let mut projection = RuntimeContextProjection::new();
        projection.observe_committed(4, Some(sections("retained")));
        projection.observe_replacement(&[4]);
        // After displacement the same facts reissue with the override wording.
        let reissued = projection.project(&sections("retained")).unwrap();
        assert!(reissued.text.contains("It replaces earlier versions"));
        assert!(reissued.text.contains("\n\nretained\n"));
    }

    #[test]
    fn runtime_context_restore_scans_newest_first_to_surface() {
        // Only the visible (on-surface) snapshot is retained; displaced older
        // snapshots are ignored.
        let projection = RuntimeContextProjection::restore(
            vec![(7, Some(sections("new"))), (3, Some(sections("old")))],
            |seq| seq == 3,
        );
        assert!(projection.project(&sections("new")).is_some());
        let projection =
            RuntimeContextProjection::restore(vec![(3, Some(sections("old")))], |seq| seq == 3);
        assert!(projection.project(&sections("old")).is_none());
        // Legacy snapshots without structured contributions never dedupe but
        // still switch the intro to the replacement wording.
        let projection = RuntimeContextProjection::restore(vec![(5, None)], |_| true);
        let next = projection.project(&sections("next")).unwrap();
        assert!(next.text.contains("It replaces earlier versions"));
    }

    #[test]
    fn escape_matches_js_regex_semantics() {
        assert_eq!(escape_system_reminder_text("no tags"), "no tags");
        assert_eq!(
            escape_system_reminder_text("a </system-reminder> b"),
            "a <\\/system-reminder> b"
        );
        // Case-insensitive, whitespace-tolerant, and global.
        assert_eq!(
            escape_system_reminder_text("</SYSTEM-REMINDER\n\t></system-reminder  >"),
            "<\\/SYSTEM-REMINDER\n\t><\\/system-reminder  >"
        );
        // No closing `>` means no match.
        assert_eq!(
            escape_system_reminder_text("</system-reminder"),
            "</system-reminder"
        );
        assert_eq!(
            escape_system_reminder_text("</system-reminderx>"),
            "</system-reminderx>"
        );
    }

    #[test]
    fn assembler_blocks_drop_tool_calls_on_max_tokens_and_prune_replay() {
        use crate::{BlockType, FinishReason, ReplayState, StreamChunk, ToolRequest};
        let call = crate::ToolRequest {
            id: dsh_core::ToolCallId::from("c1"),
            name: "read".into(),
            arguments: "{}".into(),
        };
        let mut assembler = BlockAssembler::new();
        assembler.push(&StreamChunk::BlockStart {
            index: 0,
            block_type: BlockType::Text,
        });
        assembler.push(&StreamChunk::TextDelta {
            index: 0,
            text: "hello".into(),
        });
        assembler.push(&StreamChunk::BlockStart {
            index: 1,
            block_type: BlockType::ToolCall,
        });
        assembler.push(&StreamChunk::BlockEnd {
            index: 1,
            block: crate::ContentBlock::ToolCall(ToolRequest {
                id: dsh_core::ToolCallId::from("c1"),
                name: "read".into(),
                arguments: "{}".into(),
            }),
        });
        assembler.push(&StreamChunk::Finish {
            reason: FinishReason::MaxTokens,
            replay_state: Some(ReplayState {
                response: json!({"id": "resp"}),
                blocks: Some(vec![json!("b0"), json!("b1")]),
            }),
        });
        // The tool call is dropped but the text survives.
        assert_eq!(assembler.blocks().len(), 1);
        // Replay entries are pruned in step.
        let replay = assembler.replay_state().unwrap();
        assert_eq!(replay.blocks.unwrap(), vec![json!("b0")]);
        let _ = call;

        // Misaligned replay metadata invalidates the envelope.
        let mut assembler = BlockAssembler::new();
        assembler.push(&StreamChunk::TextDelta {
            index: 0,
            text: "hi".into(),
        });
        assembler.push(&StreamChunk::Finish {
            reason: FinishReason::Stop,
            replay_state: Some(ReplayState {
                response: json!({}),
                blocks: Some(vec![json!("b0"), json!("b1")]),
            }),
        });
        assert!(assembler.replay_state().is_none());
    }

    #[test]
    fn assembler_interrupted_blocks_keep_only_textual_content() {
        use crate::{BlockType, StreamChunk};
        let mut assembler = BlockAssembler::new();
        assembler.push(&StreamChunk::BlockStart {
            index: 0,
            block_type: BlockType::Text,
        });
        assembler.push(&StreamChunk::TextDelta {
            index: 0,
            text: "visible".into(),
        });
        assembler.push(&StreamChunk::BlockStart {
            index: 1,
            block_type: BlockType::ToolCall,
        });
        assembler.push(&StreamChunk::ToolCallDelta {
            index: 1,
            id: dsh_core::ToolCallId::from("c1"),
            name: Some("read".into()),
            arguments_delta: "{".into(),
        });
        assembler.push(&StreamChunk::BlockStart {
            index: 2,
            block_type: BlockType::Text,
        });
        assembler.push(&StreamChunk::TextDelta {
            index: 2,
            text: "  ".into(),
        });
        let blocks = assembler.interrupted_blocks();
        assert_eq!(blocks.len(), 1);
        assert!(matches!(&blocks[0], crate::ContentBlock::Text { text } if text == "visible"));
    }

    #[test]
    fn accumulator_packs_and_raw_chunks_round_trip() {
        use crate::StreamChunk;
        let mut acc = AssistantStreamAccumulator::default();
        acc.push(
            100,
            StreamChunk::TextDelta {
                index: 0,
                text: "a".into(),
            },
        );
        acc.push(
            150,
            StreamChunk::TextDelta {
                index: 0,
                text: "b".into(),
            },
        );
        acc.push(
            200,
            StreamChunk::ReasoningDelta {
                index: 1,
                text: "r".into(),
            },
        );
        let stream = acc.snapshot();
        assert_eq!(stream.len(), 2);
        match &stream[0] {
            AssistantStreamRecord::TextChunks {
                time0,
                index,
                dt,
                texts,
            } => {
                assert_eq!(*time0, 100);
                assert_eq!(*index, 0);
                assert_eq!(dt, &vec![50]);
                assert_eq!(texts, &vec!["a".to_string(), "b".to_string()]);
            }
            other => panic!("expected packed text run, got {other:?}"),
        }
        // Tool-call deltas with distinct ids never share a run.
        let mut acc = AssistantStreamAccumulator::default();
        acc.push(
            0,
            StreamChunk::ToolCallDelta {
                index: 0,
                id: dsh_core::ToolCallId::from("c1"),
                name: Some("f".into()),
                arguments_delta: "{".into(),
            },
        );
        acc.push(
            10,
            StreamChunk::ToolCallDelta {
                index: 0,
                id: dsh_core::ToolCallId::from("c1"),
                name: Some("f".into()),
                arguments_delta: "}".into(),
            },
        );
        assert_eq!(acc.snapshot().len(), 1);
        acc.push(
            20,
            StreamChunk::ToolCallDelta {
                index: 0,
                id: dsh_core::ToolCallId::from("c2"),
                name: Some("f".into()),
                arguments_delta: "{".into(),
            },
        );
        assert_eq!(acc.snapshot().len(), 2);
    }

    #[test]
    fn attempt_frames_follow_revision_and_index_contract() {
        use crate::{AssistantEventType, StreamChunk};
        let session = dsh_core::SessionId::from("sess");
        let mut attempt = AssistantStreamAttempt::new(&session, 3, 1, 2);
        assert_eq!(attempt.attempt_id.0, "sess:3");
        let start = attempt.start_frame(1);
        assert!(matches!(
            start,
            crate::AssistantFrame::Start { revision: 1, .. }
        ));
        let frame = attempt.push(
            StreamChunk::TextDelta {
                index: 0,
                text: "x".into(),
            },
            5,
            2,
        );
        assert!(matches!(
            frame,
            crate::AssistantFrame::Chunk {
                index: 0,
                time: 5,
                revision: 2,
                ..
            }
        ));
        assert!(!attempt.ended());
        let end = attempt
            .settle(AssistantEventType::Message, 3, || {
                Ok::<_, ()>(dsh_core::SessionSeq::try_from(9u64).unwrap())
            })
            .unwrap();
        assert!(matches!(
            end,
            crate::AssistantFrame::End {
                index: 1,
                outcome: crate::AssistantSettlement::Committed { .. },
                ..
            }
        ));
        assert!(attempt.ended());
    }
}
