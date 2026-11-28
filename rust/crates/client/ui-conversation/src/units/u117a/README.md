# Client conversation lane (native)

Native Rust ports of the `ui-conversation-tools` lane's client packages.

| Unit | Module | Ported from |
| --- | --- | --- |
| `ui-conversation/u117a` | `records`, `assembler`, `l10n`/`locales` | `contract/records.ts`, `conversation/assembler.ts`, `locales.ts` |
| `ui-chat/u115a` | `process`, `l10n`/`locales` | `conversation-nodes/process-activity.ts`, `chat/step-process.ts`, `locale.ts` |
| `ui-approval/u124a` | `card` | `ApprovalCard.tsx`, `ApprovalPanel.tsx`, CSS geometry |
| `ui-message-feedback/u125c` | `controller` | `controller.ts` |
| `ui-user-questions/u123a` | `reply`, `draft` | `question-reply.ts`, `draft-store.ts`, `QuestionComposer.tsx` draft rules |
| `ui-session-panel/u126b` | `visibility` | `visibility.ts` |
| `ui-session/u123a` | `pending` | pending-interaction domains in `index.ts` |
| `ui-renderer/u124a` | `registry` | slot ownership rules in `registry.ts` |

Locale tables are generated verbatim from the TypeScript dictionaries; lookups
fall back `language → en → zh` and render a missing key as `namespace:key`.

## Cross-lane facades

- **Event source.** `assembler::Event` mirrors `dsh_core::EventEnvelope`
  (`kind`, `seq`, `time`, `data`). The host/session lane converts envelopes;
  the assembler drops durable events whose `seq` does not advance.
- **Feedback remote.** `controller::FeedbackRemote` is the narrow face of the
  BFF `messageFeedback.list/put/delete` methods owned by the API lane.
- **Pending answers.** `PendingDomain<D>` keeps the settle delegate generic so
  the session-controller lane supplies its own async answer type.
- **Persistence.** `DraftStore` and `SessionPanelState::restore` serialize to
  the Web keys (`dsh.user-questions.drafts.v1`, `dsh.sessionPanel.pinned`);
  the storage backend belongs to the workspace/settings lane.

## Known Limitations and Deferred Work

- The GPUI shell (`apps/dsh-gpui`) is outside this lane; it must route session
  events into `ConversationAssembler` and render these models.
- Per-tool card bodies (diff, terminal, web results) render generically until
  the shell lane wires their views.
