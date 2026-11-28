//! Rust port of `packages/experimental/hook-protocol` (unit `u082b`).
//!
//! Shared, non-plugin hook protocol library: matching, command execution and
//! decoding, restrictive outcome merging, durable event helpers, and detached
//! run quiescence. Claude Code and Codex bridges own their distinct payloads,
//! environment rules, matcher mode, and typed extension-point mappings.
//!
//! Cross-lane facades: the runner needs a shell executor — [`ShellHookExecutor`]
//! is the narrow contract this crate consumes; the shell lane's implementation
//! plugs in behind it. Session event appending is represented as plain data
//! construction ([`hook_invoked_event`], [`hook_result_event`]) so the session
//! lane owns the durable append itself.

pub mod types {
    //! Dialect-neutral vocabulary shared by the Claude Code and Codex hook bridges.

    /// The bridge that ran a hook — the CC bridge stamps `claude-code`, the
    /// Codex bridge `codex`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum HookDialect {
        /// Claude Code bridge.
        ClaudeCode,
        /// Codex bridge.
        Codex,
    }

    impl HookDialect {
        /// The wire spelling stamped onto `hook/invoked` events.
        pub fn as_str(self) -> &'static str {
            match self {
                Self::ClaudeCode => "claude-code",
                Self::Codex => "codex",
            }
        }
    }

    /// One configured command hook — the `{ type: 'command', command, timeout? }`
    /// shape shared by both dialects.
    #[derive(Debug, Clone)]
    pub struct CommandHook {
        /// The shell command line to run.
        pub command: String,
        /// Per-hook timeout in SECONDS (the wire unit); the runner converts to ms.
        pub timeout_sec: Option<f64>,
    }

    /// One matcher group: a `matcher` pattern (absent / `''` / `'*'` =
    /// match-all) plus the command hooks that run when it matches.
    #[derive(Debug, Clone)]
    pub struct MatcherGroup {
        /// The matcher pattern; `None` is match-all.
        pub matcher: Option<String>,
        /// Command hooks that run when the matcher selects the subject.
        pub hooks: Vec<CommandHook>,
    }

    /// How a matcher pattern is interpreted. Claude Code uses literal when the
    /// pattern is purely `[A-Za-z0-9_|]+` (pipe = exact-match alternation) and
    /// regex otherwise; Codex is always regex.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum MatcherMode {
        /// Claude Code literal-or-regex interpretation.
        ClaudeCode,
        /// Codex always-regex interpretation.
        Codex,
    }

    impl MatcherMode {
        /// The wire spelling used in diagnostics.
        pub fn as_str(self) -> &'static str {
            match self {
                Self::ClaudeCode => "claude-code",
                Self::Codex => "codex",
            }
        }
    }

    /// The neutral blocking decision a hook expressed.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum HookDecision {
        /// `approve` — legacy top-level permit.
        Approve,
        /// `allow` — permissionDecision permit.
        Allow,
        /// `block` — legacy top-level forbid.
        Block,
        /// `deny` — permissionDecision forbid.
        Deny,
        /// `ask` — permissionDecision confirmation request.
        Ask,
    }

    impl HookDecision {
        /// The wire spelling.
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Approve => "approve",
                Self::Allow => "allow",
                Self::Block => "block",
                Self::Deny => "deny",
                Self::Ask => "ask",
            }
        }
    }

    /// The dialect-neutral OUTCOME a hook produced, parsed from its exit code +
    /// stdout JSON + stderr by [`super::codec::parse_hook_output`]. Every field
    /// is optional because a hook may exercise any subset.
    #[derive(Debug, Clone, Default)]
    pub struct HookOutput {
        /// The raw process exit code (`None` if the hook could not be run).
        pub exit_code: Option<i32>,
        /// Trimmed stderr — the block-reason source on a blocking (exit 2) hook.
        pub stderr: String,
        /// Trimmed stdout, verbatim. Empty string when the hook produced none.
        pub stdout: String,
        /// `false` ⇒ the hook asked to halt; pairs with `stop_reason`.
        pub continue_: Option<bool>,
        /// Human-readable reason shown when `continue_` is `false`.
        pub stop_reason: Option<String>,
        /// The neutral blocking decision a hook expressed.
        pub decision: Option<HookDecision>,
        /// The reason/explanation accompanying `decision`.
        pub reason: Option<String>,
        /// Event discriminator claimed by `hookSpecificOutput`.
        pub hook_event_name: Option<String>,
        /// Extra context to inject for the next model request.
        pub additional_context: Option<String>,
        /// A warning surfaced to the user.
        pub system_message: Option<String>,
        /// A tool-input rewrite a hook requested. PARSED but NOT honored.
        pub updated_input:
            Option<dsh_prelude::serde_json::Map<String, dsh_prelude::serde_json::Value>>,
    }
}

pub mod errors {
    //! Structured error identity that hook-backed tool policies record on
    //! denied and blocked calls.

    /// Error name shared by every hook policy failure.
    pub const HOOK_ERROR_NAME: &str = "HookError";

    /// Code for a call a `PreToolUse` hook denied before dispatch; the model
    /// should not retry the call unchanged.
    pub const HOOK_DENIED: &str = "HOOK_DENIED";

    /// Code for a result a `PostToolUse` hook blocked after dispatch; the
    /// hook's feedback replaces the result.
    pub const HOOK_BLOCKED: &str = "HOOK_BLOCKED";
}

pub mod matcher {
    //! Matching and command-group selection shared by both hook dialects.

    use regex::Regex;

    use super::types::{MatcherGroup, MatcherMode};

    /// True for an absent / empty / `'*'` pattern — the match-all sentinels.
    fn is_match_all(matcher: Option<&str>) -> bool {
        matches!(matcher, None | Some("") | Some("*"))
    }

    /// A Claude-literal pattern is purely word chars + `|`.
    fn is_claude_literal(pattern: &str) -> bool {
        !pattern.is_empty()
            && pattern
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '|')
    }

    /// Compile an unanchored matcher regex; invalid patterns return `None`.
    fn compile_regex(pattern: &str) -> Option<Regex> {
        Regex::new(pattern).ok()
    }

    /// Validate one matcher before a bridge accepts its config group. Returns
    /// `None` for a valid matcher, otherwise a stable diagnostic.
    pub fn matcher_diagnostic(matcher: Option<&str>, mode: MatcherMode) -> Option<String> {
        if is_match_all(matcher) {
            return None;
        }
        let pattern = matcher.expect("not match-all");
        if mode == MatcherMode::ClaudeCode && is_claude_literal(pattern) {
            return None;
        }
        if compile_regex(pattern).is_none() {
            return Some(format!(
                "invalid {} regex matcher {}",
                mode.as_str(),
                dsh_prelude::serde_json::to_string(pattern).unwrap_or_default()
            ));
        }
        None
    }

    /// Whether `matcher` selects `query` under the given dialect. Claude
    /// literal patterns exact-match pipe-separated alternatives; all other
    /// patterns are unanchored regexes. Invalid regexes return `false` rather
    /// than throwing.
    pub fn matches_matcher(matcher: Option<&str>, query: &str, mode: MatcherMode) -> bool {
        if is_match_all(matcher) {
            return true;
        }
        let pattern = matcher.expect("not match-all");
        if mode == MatcherMode::ClaudeCode && is_claude_literal(pattern) {
            return pattern.split('|').any(|alternative| alternative == query);
        }
        compile_regex(pattern).is_some_and(|regex| regex.is_match(query))
    }

    /// Select configured groups that have command hooks and match the event
    /// subject, in config order.
    pub fn select_hook_groups<'a>(
        groups: Option<&'a [MatcherGroup]>,
        query: &str,
        mode: MatcherMode,
    ) -> Vec<&'a MatcherGroup> {
        groups
            .unwrap_or(&[])
            .iter()
            .filter(|group| {
                !group.hooks.is_empty() && matches_matcher(group.matcher.as_deref(), query, mode)
            })
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::super::types::MatcherMode;
        use super::*;

        #[test]
        fn match_all_sentinels() {
            for matcher in [None, Some(""), Some("*")] {
                assert!(matches_matcher(matcher, "anything", MatcherMode::Codex));
                assert!(matcher_diagnostic(matcher, MatcherMode::Codex).is_none());
            }
        }

        #[test]
        fn claude_literal_pipe_alternation() {
            assert!(matches_matcher(
                Some("Write|Edit"),
                "Write",
                MatcherMode::ClaudeCode
            ));
            assert!(matches_matcher(
                Some("Write|Edit"),
                "Edit",
                MatcherMode::ClaudeCode
            ));
            assert!(!matches_matcher(
                Some("Write|Edit"),
                "WriteFile",
                MatcherMode::ClaudeCode
            ));
            // In codex mode the same pattern is a regex: pipe alternation matches unanchored.
            assert!(matches_matcher(
                Some("Write|Edit"),
                "WriteFile",
                MatcherMode::Codex
            ));
        }

        #[test]
        fn regex_patterns_are_unanchored() {
            assert!(matches_matcher(
                Some("^Write.*"),
                "WriteFile",
                MatcherMode::ClaudeCode
            ));
            assert!(matches_matcher(
                Some("tool"),
                "some_tool_name",
                MatcherMode::Codex
            ));
            assert!(!matches_matcher(
                Some("^tool$"),
                "some_tool_name",
                MatcherMode::Codex
            ));
        }

        #[test]
        fn invalid_regex_never_matches_and_diagnoses() {
            assert!(!matches_matcher(Some("(["), "x", MatcherMode::Codex));
            let diagnostic = matcher_diagnostic(Some("(["), MatcherMode::Codex).unwrap();
            assert!(diagnostic.starts_with("invalid codex regex matcher"));
            // But a literal-only pattern is valid in claude mode without regex compilation.
            assert!(matcher_diagnostic(Some("A|B"), MatcherMode::ClaudeCode).is_none());
            assert!(matcher_diagnostic(Some("A|B"), MatcherMode::Codex).is_none());
        }
    }
}

pub mod codec {
    //! Decode hook process outcomes for both dialects. Exit 0 may carry
    //! structured JSON or plain stdout; exit 2 blocks with stderr as the
    //! reason; every other exit is a non-blocking error. Total: malformed JSON
    //! remains plain stdout.

    use dsh_prelude::serde_json::{Map, Value};

    use super::types::{HookDecision, HookOutput};

    /// The exit code a hook uses to signal a blocking error (stderr → model).
    const BLOCKING_EXIT_CODE: i32 = 2;

    /// The legacy TOP-LEVEL `decision` is only `approve`/`block` in both
    /// reference schemas.
    fn top_level_decision_of(value: Option<&str>) -> Option<HookDecision> {
        match value {
            Some("approve") => Some(HookDecision::Approve),
            Some("block") => Some(HookDecision::Block),
            _ => None,
        }
    }

    /// A `hookSpecificOutput.permissionDecision` is `allow`/`deny`/`ask` only.
    fn permission_decision_of(value: Option<&str>) -> Option<HookDecision> {
        match value {
            Some("allow") => Some(HookDecision::Allow),
            Some("deny") => Some(HookDecision::Deny),
            Some("ask") => Some(HookDecision::Ask),
            _ => None,
        }
    }

    fn str_field<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
        obj.get(key).and_then(Value::as_str)
    }

    /// Decode process output into a dialect-neutral hook outcome. When
    /// `expected_event_name` is set, a missing or different
    /// `hookSpecificOutput.hookEventName` discards only its event-scoped
    /// fields; omitting the guard applies the block as-is.
    pub fn parse_hook_output(
        exit_code: Option<i32>,
        stdout: &str,
        stderr: &str,
        expected_event_name: Option<&str>,
    ) -> HookOutput {
        let trimmed_err = stderr.trim().to_string();
        let trimmed_out = stdout.trim().to_string();
        let mut output = HookOutput {
            exit_code,
            stderr: trimmed_err.clone(),
            stdout: trimmed_out.clone(),
            ..Default::default()
        };

        if exit_code == Some(BLOCKING_EXIT_CODE) {
            output.decision = Some(HookDecision::Block);
            if !trimmed_err.is_empty() {
                output.reason = Some(trimmed_err.clone());
            }
        }

        if exit_code == Some(0) && trimmed_out.starts_with('{') {
            if let Ok(Value::Object(parsed)) =
                dsh_prelude::serde_json::from_str::<Value>(&trimmed_out)
            {
                apply_structured(&mut output, &parsed, expected_event_name);
            }
        }

        output
    }

    /// Fold a parsed structured-stdout object into `output`.
    fn apply_structured(
        output: &mut HookOutput,
        parsed: &Map<String, Value>,
        expected_event_name: Option<&str>,
    ) {
        if let Some(cont) = parsed.get("continue").and_then(Value::as_bool) {
            output.continue_ = Some(cont);
        }
        if let Some(stop_reason) = str_field(parsed, "stopReason") {
            output.stop_reason = Some(stop_reason.to_string());
        }
        if let Some(sys_msg) = str_field(parsed, "systemMessage") {
            output.system_message = Some(sys_msg.to_string());
        }

        if let Some(decision) = top_level_decision_of(str_field(parsed, "decision")) {
            output.decision = Some(decision);
        }
        if let Some(reason) = str_field(parsed, "reason") {
            output.reason = Some(reason.to_string());
        }

        if let Some(Value::Object(hso)) = parsed.get("hookSpecificOutput") {
            if let Some(event_name) = str_field(hso, "hookEventName") {
                // Always surface the discriminator, even on a mismatch.
                output.hook_event_name = Some(event_name.to_string());
            }
            let claimed = str_field(hso, "hookEventName");
            if expected_event_name.is_some() && claimed != expected_event_name {
                return;
            }
            if let Some(permission) = permission_decision_of(str_field(hso, "permissionDecision")) {
                output.decision = Some(permission);
            }
            if let Some(reason) = str_field(hso, "permissionDecisionReason") {
                output.reason = Some(reason.to_string());
            }
            if let Some(add_ctx) = str_field(hso, "additionalContext") {
                output.additional_context = Some(add_ctx.to_string());
            }
            if let Some(Value::Object(updated)) = hso.get("updatedInput") {
                output.updated_input = Some(updated.clone());
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn exit_two_blocks_with_stderr_reason() {
            let output = parse_hook_output(Some(2), "", "no you don't\n", None);
            assert_eq!(output.decision, Some(HookDecision::Block));
            assert_eq!(output.reason.as_deref(), Some("no you don't"));
            assert_eq!(output.stderr, "no you don't");
        }

        #[test]
        fn clean_exit_parses_structured_stdout() {
            let stdout = r#"{"decision":"approve","reason":"looks fine","systemMessage":"hi"}"#;
            let output = parse_hook_output(Some(0), stdout, "", None);
            assert_eq!(output.decision, Some(HookDecision::Approve));
            assert_eq!(output.reason.as_deref(), Some("looks fine"));
            assert_eq!(output.system_message.as_deref(), Some("hi"));
        }

        #[test]
        fn out_of_band_deny_is_invalid_and_ignored() {
            let output = parse_hook_output(Some(0), r#"{"decision":"deny"}"#, "", None);
            assert_eq!(output.decision, None);
        }

        #[test]
        fn permission_decision_overrides_top_level() {
            let stdout = r#"{"decision":"approve","hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"no"}}"#;
            let output = parse_hook_output(Some(0), stdout, "", Some("PreToolUse"));
            assert_eq!(output.decision, Some(HookDecision::Deny));
            assert_eq!(output.reason.as_deref(), Some("no"));
        }

        #[test]
        fn mismatched_event_discards_event_scoped_fields() {
            let stdout = r#"{"hookSpecificOutput":{"hookEventName":"Stop","permissionDecision":"deny","additionalContext":"x"}}"#;
            let output = parse_hook_output(Some(0), stdout, "", Some("PreToolUse"));
            assert_eq!(output.hook_event_name.as_deref(), Some("Stop"));
            assert_eq!(output.decision, None);
            assert_eq!(output.additional_context, None);
        }

        #[test]
        fn malformed_json_remains_plain_stdout() {
            let output = parse_hook_output(Some(0), "{not json", "", None);
            assert_eq!(output.stdout, "{not json");
            assert_eq!(output.decision, None);
        }

        #[test]
        fn non_object_stdout_is_plain() {
            let output = parse_hook_output(Some(0), "plain text output", "", None);
            assert_eq!(output.stdout, "plain text output");
            assert_eq!(output.decision, None);
        }
    }
}

pub mod merge {
    //! Merge matched hooks into one most-restrictive outcome. Permission
    //! precedence is `deny > ask > allow`; the first `continue:false` stop is
    //! sticky; reasons for the winning rank are joined; context and system
    //! messages accumulate in hook order.

    use std::collections::BTreeMap;

    use super::types::{HookDecision, HookOutput};

    /// The single decision a hook point resolves to after merging.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub enum MergedDecision {
        /// At least one hook permits and none stricter fired.
        Allow,
        /// At least one hook asks for confirmation and none denies.
        Ask,
        /// At least one hook forbids.
        Deny,
        /// No hook expressed a decision.
        #[default]
        None,
    }

    /// The folded outcome of every hook that matched one point.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct MergedHookOutcome {
        /// The most-restrictive permission decision across all hooks.
        pub decision: MergedDecision,
        /// Joined (`\n\n`) reasons from every blocking/denying hook.
        pub reason: Option<String>,
        /// `true` when any hook asked to halt (`continue:false`).
        pub stop: bool,
        /// The first halting hook's stop reason, when one halted.
        pub stop_reason: Option<String>,
        /// Every hook's additional context, in hook order.
        pub additional_context: Vec<String>,
        /// Every hook's system message, in hook order.
        pub system_messages: Vec<String>,
    }

    /// Rank a single hook's decision for the deny>ask>allow precedence
    /// (higher = stricter).
    fn rank(decision: Option<HookDecision>) -> u32 {
        match decision {
            Some(HookDecision::Deny) | Some(HookDecision::Block) => 3,
            Some(HookDecision::Ask) => 2,
            Some(HookDecision::Approve) | Some(HookDecision::Allow) => 1,
            None => 0,
        }
    }

    fn decision_for_rank(max_rank: u32) -> MergedDecision {
        match max_rank {
            3 => MergedDecision::Deny,
            2 => MergedDecision::Ask,
            1 => MergedDecision::Allow,
            _ => MergedDecision::None,
        }
    }

    /// Fold `outputs` (every matched hook's decoded output, in hook order)
    /// into one merged outcome. An empty list yields a neutral outcome.
    pub fn merge_hook_outputs(outputs: &[HookOutput]) -> MergedHookOutcome {
        let mut max_rank = 0u32;
        let mut reasons_by_rank: BTreeMap<u32, Vec<String>> = BTreeMap::new();
        let mut stop = false;
        let mut stop_reason: Option<String> = None;
        let mut additional_context: Vec<String> = Vec::new();
        let mut system_messages: Vec<String> = Vec::new();

        for out in outputs {
            let r = rank(out.decision);
            if r > max_rank {
                max_rank = r;
            }
            if (r == 3 || r == 2)
                && out
                    .reason
                    .as_deref()
                    .is_some_and(|reason| !reason.is_empty())
            {
                reasons_by_rank
                    .entry(r)
                    .or_default()
                    .push(out.reason.clone().expect("nonempty"));
            }
            if out.continue_ == Some(false) && !stop {
                stop = true;
                if out.stop_reason.is_some() {
                    stop_reason = out.stop_reason.clone();
                }
            }
            if let Some(ctx) = &out.additional_context {
                if !ctx.is_empty() {
                    additional_context.push(ctx.clone());
                }
            }
            if let Some(msg) = &out.system_message {
                if !msg.is_empty() {
                    system_messages.push(msg.clone());
                }
            }
        }

        let reasons = reasons_by_rank.get(&max_rank).cloned().unwrap_or_default();
        MergedHookOutcome {
            decision: decision_for_rank(max_rank),
            reason: if reasons.is_empty() {
                None
            } else {
                Some(reasons.join("\n\n"))
            },
            stop,
            stop_reason,
            additional_context,
            system_messages,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::super::types::HookDecision;
        use super::*;

        fn output(decision: Option<HookDecision>, reason: Option<&str>) -> HookOutput {
            HookOutput {
                decision,
                reason: reason.map(str::to_string),
                ..Default::default()
            }
        }

        #[test]
        fn empty_is_neutral() {
            let merged = merge_hook_outputs(&[]);
            assert_eq!(merged.decision, MergedDecision::None);
            assert!(!merged.stop);
        }

        #[test]
        fn deny_beats_ask_beats_allow() {
            let merged = merge_hook_outputs(&[
                output(Some(HookDecision::Allow), None),
                output(Some(HookDecision::Ask), Some("sure?")),
                output(Some(HookDecision::Deny), Some("no way")),
            ]);
            assert_eq!(merged.decision, MergedDecision::Deny);
            assert_eq!(merged.reason.as_deref(), Some("no way"));
        }

        #[test]
        fn winning_rank_reasons_join_in_hook_order() {
            let merged = merge_hook_outputs(&[
                output(Some(HookDecision::Deny), Some("first")),
                output(Some(HookDecision::Ask), Some("ignored ask reason")),
                output(Some(HookDecision::Block), Some("second")),
            ]);
            assert_eq!(merged.reason.as_deref(), Some("first\n\nsecond"));
        }

        #[test]
        fn first_stop_is_sticky() {
            let mut halting = output(None, None);
            halting.continue_ = Some(false);
            halting.stop_reason = Some("halt one".into());
            let mut second = output(None, None);
            second.continue_ = Some(false);
            second.stop_reason = Some("halt two".into());
            let merged = merge_hook_outputs(&[halting, second]);
            assert!(merged.stop);
            assert_eq!(merged.stop_reason.as_deref(), Some("halt one"));
        }

        #[test]
        fn context_and_messages_accumulate_in_order() {
            let mut a = output(None, None);
            a.additional_context = Some("ctx-a".into());
            a.system_message = Some("msg-a".into());
            let mut b = output(None, None);
            b.additional_context = Some("ctx-b".into());
            let merged = merge_hook_outputs(&[a, b]);
            assert_eq!(merged.additional_context, vec!["ctx-a", "ctx-b"]);
            assert_eq!(merged.system_messages, vec!["msg-a"]);
        }
    }
}

pub mod events {
    //! Durable, log-only hook events as plain data. The session lane owns the
    //! append; this module derives exactly the payload fields the TypeScript
    //! `appendHookInvoked`/`appendHookResult` write.

    use dsh_prelude::serde_json::{Value, json};

    use super::types::HookOutput;

    /// The reference default for the stderr summary cap (both bridges' config
    /// default).
    pub const DEFAULT_STDERR_SUMMARY_MAX_CHARS: usize = 500;

    /// What identifies a hook invocation across its invoked/result pair.
    #[derive(Debug, Clone)]
    pub struct HookInvocation {
        /// The open turn the invocation lives inside.
        pub turn: u64,
        /// The hook point (`PreToolUse`, `Stop`, …).
        pub point: String,
        /// The bridge dialect that ran it, in its wire spelling.
        pub dialect: String,
        /// A stable id correlating the invoked event with its result.
        pub handler_id: String,
        /// The matcher-group pattern; absent matchers are omitted.
        pub matcher: Option<String>,
    }

    /// The outcome half of the pair, before payload derivation.
    pub struct HookResultRecord {
        /// The open turn the invocation lives inside.
        pub turn: u64,
        /// The hook point.
        pub point: String,
        /// The handler id pairing this result with its invocation.
        pub handler_id: String,
        /// The decoded outcome the run produced.
        pub output: HookOutput,
        /// Character cap for the derived stderr summary.
        pub stderr_summary_max_chars: usize,
        /// Wall-clock duration of the run — durable audit timing.
        pub duration_ms: f64,
    }

    /// Truncate a hook's stderr for the durable summary: trimmed, `None` when
    /// empty, cut at `max_chars` with an ellipsis when over.
    pub fn summarize_stderr(stderr: &str, max_chars: usize) -> Option<String> {
        let trimmed = stderr.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.chars().count() > max_chars {
            let cut: String = trimmed.chars().take(max_chars).collect();
            Some(format!("{cut}…"))
        } else {
            Some(trimmed.to_string())
        }
    }

    /// Build the `hook/invoked` payload; absent matchers are omitted.
    pub fn hook_invoked_event(invocation: &HookInvocation) -> Value {
        let mut payload = json!({
            "turn": invocation.turn,
            "point": invocation.point,
            "dialect": invocation.dialect,
            "handlerId": invocation.handler_id,
        });
        if let Some(matcher) = &invocation.matcher {
            payload["matcher"] = json!(matcher);
        }
        payload
    }

    /// Build the `hook/result` payload paired with `hook/invoked`. The
    /// recorded decision is the parsed decision, then `stop` for
    /// `continue:false`, else `pass`; stderr is trimmed and capped, and an
    /// absent process exit stays omitted.
    pub fn hook_result_event(record: &HookResultRecord) -> Value {
        let output = &record.output;
        let decision =
            output
                .decision
                .map(|d| d.as_str())
                .unwrap_or(if output.continue_ == Some(false) {
                    "stop"
                } else {
                    "pass"
                });
        let mut payload = json!({
            "turn": record.turn,
            "point": record.point,
            "handlerId": record.handler_id,
            "decision": decision,
            "durationMs": record.duration_ms,
        });
        if let Some(exit_code) = output.exit_code {
            payload["exitCode"] = json!(exit_code);
        }
        if let Some(summary) = summarize_stderr(&output.stderr, record.stderr_summary_max_chars) {
            payload["stderrSummary"] = json!(summary);
        }
        payload
    }

    #[cfg(test)]
    mod tests {
        use super::super::types::HookDecision;
        use super::*;

        #[test]
        fn summarize_trims_caps_and_omits() {
            assert_eq!(summarize_stderr("  \n", 500), None);
            assert_eq!(summarize_stderr("  hi  ", 500).as_deref(), Some("hi"));
            let long = "x".repeat(600);
            let summary = summarize_stderr(&long, 500).unwrap();
            assert!(summary.ends_with('…'));
            assert_eq!(summary.chars().count(), 501);
        }

        #[test]
        fn invoked_payload_omits_absent_matcher() {
            let invocation = HookInvocation {
                turn: 3,
                point: "PreToolUse".into(),
                dialect: "claude-code".into(),
                handler_id: "h-1".into(),
                matcher: None,
            };
            let payload = hook_invoked_event(&invocation);
            assert_eq!(payload["turn"], json!(3));
            assert!(payload.get("matcher").is_none());
        }

        #[test]
        fn result_decision_precedence() {
            let record = HookResultRecord {
                turn: 1,
                point: "Stop".into(),
                handler_id: "h".into(),
                output: HookOutput {
                    continue_: Some(false),
                    ..Default::default()
                },
                stderr_summary_max_chars: 500,
                duration_ms: 12.0,
            };
            assert_eq!(hook_result_event(&record)["decision"], json!("stop"));
            let decided = HookResultRecord {
                turn: 1,
                point: "Stop".into(),
                handler_id: "h".into(),
                output: HookOutput {
                    decision: Some(HookDecision::Deny),
                    continue_: Some(false),
                    exit_code: Some(2),
                    stderr: "  err  ".into(),
                    ..Default::default()
                },
                stderr_summary_max_chars: 500,
                duration_ms: 5.0,
            };
            let payload = hook_result_event(&decided);
            assert_eq!(payload["decision"], json!("deny"));
            assert_eq!(payload["exitCode"], json!(2));
            assert_eq!(payload["stderrSummary"], json!("err"));
        }
    }
}

pub mod detached {
    //! Quiescence tracking for emit-shaped hook runs that no extension point
    //! awaits. Bridges track the run plus its continuation, pass the tracker
    //! cancellation into execution, and drain on disposal so no process or
    //! late callback outlives the fiber.

    use std::sync::{Arc, Mutex};

    use dsh_prelude::tokio::task::JoinHandle;
    use tokio_util::sync::CancellationToken;

    /// In-flight registry for one bridge's detached hook runs.
    pub struct DetachedRuns {
        token: CancellationToken,
        inflight: Arc<Mutex<Vec<JoinHandle<()>>>>,
    }

    /// Create a tracker (one per bridge `apply()`); settled runs are pruned so
    /// a long-lived session does not accumulate them.
    pub fn create_detached_runs() -> DetachedRuns {
        DetachedRuns {
            token: CancellationToken::new(),
            inflight: Arc::new(Mutex::new(Vec::new())),
        }
    }

    impl DetachedRuns {
        /// The cancellation token every tracked run must observe. [`drain`]
        /// fires it so a still-running hook process is killed rather than
        /// awaited out to its timeout.
        pub fn token(&self) -> CancellationToken {
            self.token.clone()
        }

        /// Register one detached run until it settles. Rejection handling is
        /// the caller's job; the tracker holds the chain for quiescence only.
        pub fn track(&self, run: impl std::future::Future<Output = ()> + Send + 'static) {
            let handle = dsh_prelude::tokio::spawn(run);
            self.inflight
                .lock()
                .expect("inflight poisoned")
                .push(handle);
        }

        /// Cancel the token, then resolve once every tracked chain has
        /// settled — including chains tracked while the drain is in progress.
        pub async fn drain(&self) {
            self.token.cancel();
            loop {
                let handles: Vec<JoinHandle<()>> = {
                    let mut inflight = self.inflight.lock().expect("inflight poisoned");
                    if inflight.is_empty() {
                        break;
                    }
                    inflight.drain(..).collect()
                };
                for handle in handles {
                    let _ = handle.await;
                }
            }
        }
    }
}

pub mod runner {
    //! Execute command hooks through a shell executor facade. The bridge
    //! supplies the trusted stdin payload and dialect environment; this module
    //! decodes the captured outcome.
    //!
    //! Cross-lane facade: [`HookShellExecutor`] is the narrow contract the
    //! shell lane implements — resolve a request, execute it, capture stdout/
    //! stderr/exit code with timeout and cancellation.

    use std::collections::HashMap;

    use dsh_prelude::async_trait;
    use tokio_util::sync::CancellationToken;

    use super::codec::parse_hook_output;
    use super::types::{CommandHook, HookOutput};

    /// The reference default per-hook timeout, in ms (10 minutes) — the value
    /// both Claude Code and Codex apply to a hook whose config sets no
    /// `timeout`.
    pub const DEFAULT_HOOK_TIMEOUT_MS: u64 = 600_000;

    /// A shell execution request as the hook runner composes it.
    pub struct HookShellRequest {
        /// The shell command line.
        pub command: String,
        /// Timeout in milliseconds.
        pub timeout_ms: u64,
        /// The serialized stdin payload.
        pub stdin: String,
        /// Cancellation token of the owning operation.
        pub token: CancellationToken,
        /// Working directory when the bridge supplies one.
        pub workdir: Option<String>,
        /// Extra env vars merged after the executor scrub.
        pub env: Option<HashMap<String, String>>,
    }

    /// The captured result of one shell run.
    pub struct HookShellResult {
        /// Process exit code; `None` when the process died by signal.
        pub exit_code: Option<i32>,
        /// Captured stdout text.
        pub stdout: String,
        /// Captured stderr text.
        pub stderr: String,
    }

    /// Narrow shell executor contract this crate consumes.
    #[async_trait]
    pub trait HookShellExecutor: Send + Sync {
        /// Run the request to completion and capture its output.
        /// Infrastructure faults (unusable workdir, missing shell) error;
        /// timeouts and cancellations are the executor's to surface as errors
        /// too — the runner decodes every failure as a non-blocking error.
        async fn execute(&self, request: HookShellRequest) -> Result<HookShellResult, String>;
    }

    /// Everything a single hook invocation needs beyond its command line.
    pub struct RunHookOptions {
        /// The JSON payload object written to the hook's stdin.
        pub payload: dsh_prelude::serde_json::Value,
        /// Extra env vars for the hook process.
        pub env: Option<HashMap<String, String>>,
        /// Working directory for the hook.
        pub cwd: Option<String>,
        /// Cancellation token of the owning operation.
        pub token: CancellationToken,
        /// Whether to append a trailing newline to the stdin payload (CC yes,
        /// Codex no).
        pub trailing_newline: bool,
        /// Timeout applied when the hook's config sets no `timeout` of its own.
        pub default_timeout_ms: u64,
        /// The event this hook is firing for; guards `hookSpecificOutput`.
        pub expected_event_name: Option<String>,
    }

    /// The decoded output plus the wall-clock duration of the run.
    pub struct RunHookResult {
        /// The decoded dialect-neutral outcome.
        pub output: HookOutput,
        /// Wall-clock duration of the run — durable on the `hook/result` event.
        pub duration_ms: f64,
    }

    /// Run `hook` with serialized stdin and decode its outcome. A
    /// hook-specific timeout in seconds overrides the default; infrastructure
    /// rejection becomes an outcome with no exit code, so this function never
    /// throws.
    pub async fn run_hook(
        shell: &dyn HookShellExecutor,
        hook: &CommandHook,
        options: RunHookOptions,
    ) -> RunHookResult {
        let started = std::time::Instant::now();
        let timeout_ms = hook
            .timeout_sec
            .map(|seconds| (seconds * 1000.0) as u64)
            .unwrap_or(options.default_timeout_ms);
        let mut stdin = options.payload.to_string();
        if options.trailing_newline {
            stdin.push('\n');
        }
        let request = HookShellRequest {
            command: hook.command.clone(),
            timeout_ms,
            stdin,
            token: options.token,
            workdir: options.cwd,
            env: options.env,
        };
        let duration = || started.elapsed().as_secs_f64() * 1000.0;
        match shell.execute(request).await {
            Ok(result) => RunHookResult {
                output: parse_hook_output(
                    result.exit_code,
                    &result.stdout,
                    &result.stderr,
                    options.expected_event_name.as_deref(),
                ),
                duration_ms: duration(),
            },
            Err(message) => RunHookResult {
                output: parse_hook_output(None, "", &message, None),
                duration_ms: duration(),
            },
        }
    }
}

pub use codec::parse_hook_output;
pub use detached::{DetachedRuns, create_detached_runs};
pub use errors::{HOOK_BLOCKED, HOOK_DENIED, HOOK_ERROR_NAME};
pub use events::{
    DEFAULT_STDERR_SUMMARY_MAX_CHARS, HookInvocation, HookResultRecord, hook_invoked_event,
    hook_result_event, summarize_stderr,
};
pub use matcher::{matcher_diagnostic, matches_matcher, select_hook_groups};
pub use merge::{MergedDecision, MergedHookOutcome, merge_hook_outputs};
pub use runner::{
    DEFAULT_HOOK_TIMEOUT_MS, HookShellExecutor, RunHookOptions, RunHookResult, run_hook,
};
pub use types::{CommandHook, HookDecision, HookDialect, HookOutput, MatcherGroup, MatcherMode};
