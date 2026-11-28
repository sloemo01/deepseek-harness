//! `u122a` — Chat-owned locale namespace and dictionaries.
//!
//! The tables in [`locale_data`] are derived views over the canonical generated
//! rows in [`crate::units::u115a::locales`] (themselves a mechanical native
//! translation of `packages/client/ui-chat/src/client/locale.ts`): zh is the
//! key-set source of truth, English is the checked fallback, and ja/es/fr/de/ru/pt
//! retain the exact shipped copy and placeholder text.

pub mod locale_data;

use dsh_ui_prelude::Locale;

pub use locale_data::{DE, EN, ES, FR, JA, PT, RU, ZH};

/// Namespace for Chat target, node, statistics, and details copy.
pub const NS: &str = "chat";

/// Chat dictionary key. Keys are the exact zh object member names; the string
/// form stays merge-friendly while [`is_chat_key`] provides the same closed-set
/// validation the TypeScript `keyof typeof zh` type gives at compile time.
pub type ChatKey = &'static str;

/// Every key declared by the zh source-of-truth dictionary, in source order.
pub const CHAT_KEYS: &[ChatKey] = &[
    "message.stepProcess.thinking",
    "message.stepProcess.read",
    "message.stepProcess.readImage",
    "message.stepProcess.write",
    "message.stepProcess.search",
    "message.stepProcess.edit",
    "message.stepProcess.commands",
    "message.stepProcess.code",
    "message.stepProcess.webSearch",
    "message.stepProcess.webFetch",
    "message.stepProcess.subagents",
    "message.stepProcess.plan",
    "message.stepProcess.questions",
    "message.stepProcess.tools",
    "message.stepProcess.prepare.read",
    "message.stepProcess.prepare.readImage",
    "message.stepProcess.prepare.write",
    "message.stepProcess.prepare.search",
    "message.stepProcess.prepare.edit",
    "message.stepProcess.prepare.commands",
    "message.stepProcess.prepare.code",
    "message.stepProcess.prepare.webSearch",
    "message.stepProcess.prepare.webFetch",
    "message.stepProcess.prepare.subagents",
    "message.stepProcess.prepare.plan",
    "message.stepProcess.prepare.questions",
    "message.stepProcess.prepare.tools",
    "message.stepProcess.done.thinking",
    "message.stepProcess.done.read",
    "message.stepProcess.done.readImage",
    "message.stepProcess.done.write",
    "message.stepProcess.done.search",
    "message.stepProcess.done.edit",
    "message.stepProcess.done.commands",
    "message.stepProcess.done.code",
    "message.stepProcess.done.webSearch",
    "message.stepProcess.done.webFetch",
    "message.stepProcess.done.subagents",
    "message.stepProcess.done.plan",
    "message.stepProcess.done.questions",
    "message.stepProcess.done.tools",
    "message.stepProcess.done.context",
    "message.stepProcess.joinTwo",
    "message.stepProcess.comma",
    "message.stepProcess.sharedPrefix",
    "message.stepProcess.more",
    "message.trigger.request",
    "message.trigger.goal",
    "message.trigger.agent",
    "message.trigger.team",
    "message.trigger.subagent",
    "message.trigger.subagent.completed",
    "message.trigger.subagent.aborted",
    "message.trigger.subagent.error",
    "message.trigger.subagent.maxTokens",
    "message.trigger.subagent.refusal",
    "message.trigger.subagent.unknown",
    "message.trigger.github",
    "message.trigger.webhook",
    "message.trigger.schedule",
    "message.trigger.job",
    "message.trigger.plugin",
    "message.trigger.explanation",
    "message.turnProcess.worked",
    "message.turnProcess.took",
    "message.turnProcess.failed",
    "view.chat",
    "image.open",
    "image.loading",
    "image.failed",
    "image.dialog",
    "image.close",
    "number.groupSeparator",
    "duration.compactSeconds",
    "duration.compactMinutes",
    "duration.milliseconds",
    "stats.counts",
    "stats.cacheHit",
    "stats.dialog.title",
    "stats.dialog.usageTitle",
    "stats.dialog.llmTime",
    "stats.dialog.toolTime",
    "stats.dialog.ttft",
    "stats.dialog.speed",
    "chat.loadingHistory",
    "chat.loadError",
    "chat.loadOlder",
    "chat.loadingOlder",
    "chat.processingOlder",
    "chat.retryOlder",
    "chat.historyStart",
    "chat.toBottom",
    "chat.deepDiving",
    "chat.deepDivingFor",
    "chat.turnNavigation.label",
    "chat.turnNavigation.jump",
    "chat.turnNavigation.jumpLoad",
    "chat.turnNavigation.turn",
    "settings.performance.title",
    "settings.performance.description",
    "settings.performance.compact",
    "settings.performance.detailed",
    "settings.links.title",
    "settings.links.description",
    "settings.links.sidebar",
    "settings.links.newTab",
    "settings.transcript.title",
    "settings.transcript.description",
    "settings.collapse.title",
    "settings.collapse.description",
    "settings.collapse.completion",
    "settings.collapse.nextInput",
    "settings.foldedReplies.title",
    "settings.foldedReplies.description",
    "settings.foldedReplies.all",
    "settings.foldedReplies.final",
    "settings.transcript.compact",
    "settings.transcript.standard",
    "settings.transcript.detailed",
    "settings.transcript.verbose",
    "fileOpen.title",
    "fileOpen.unknown",
    "message.extraBlock",
    "message.systemPrompt",
    "message.systemPromptUpdate",
    "message.toolAdded",
    "message.toolRemoved",
    "message.toolsAdded",
    "message.toolsAddedCount",
    "message.toolsChanged",
    "message.toolsRemoved",
    "message.toolsRemovedCount",
    "message.toolsUpdated",
    "message.contextInjection",
    "message.contextRecall",
    "message.referenceSummary",
    "message.referenceSeparator",
    "message.context.instructions.loaded",
    "message.context.instructions.added",
    "message.context.instructions.updated",
    "message.context.instructions.removed",
    "message.context.catalog.replaced",
    "message.context.catalog.more",
    "message.context.snapshot.supersedes",
    "message.context.relay.from",
    "message.context.recall.counts",
    "message.context.recall.truncated",
    "message.compaction",
    "message.inheritedHistory",
    "message.compaction.running",
    "message.compaction.completed",
    "message.compaction.open",
    "message.compaction.notFound",
    "message.compaction.readFailed",
    "message.compaction.landed",
    "message.compaction.commandTitle",
    "message.think",
    "message.unknownSurface",
    "message.unknownBlock",
    "message.turnProcess.toolCalls.one",
    "message.turnProcess.toolCalls.other",
    "message.turnProcess.messages.one",
    "message.turnProcess.messages.other",
    "message.turnProcess.subagents.one",
    "message.turnProcess.subagents.other",
    "message.turnProcess.thoughtForAWhile",
    "message.turnProcess.separator",
    "message.stopped",
    "message.branch",
    "message.branchUnavailable",
    "message.retry.active",
    "message.retry.cancelled",
    "message.retry.started",
    "message.continuation.requested",
    "message.retry.scheduled",
    "message.retry.status",
    "message.retry.delay",
    "message.retry.failure",
    "message.failure.auth",
    "message.taskStopped",
    "message.failure.accountSignedOut",
    "message.failure.interrupted",
    "message.failure.accountSignInRequired",
    "message.failure.quota",
    "message.turnError",
    "message.maxTokens",
    "message.maxTokens.hint",
    "message.tokensPerSecond",
    "message.turnUsage.title",
    "message.turnUsage.consumed",
    "message.turnUsage.model",
    "message.turnUsage.cacheHit",
    "message.turnUsage.input",
    "message.turnUsage.cacheRead",
    "message.turnUsage.cacheWrite",
    "message.turnUsage.output",
    "message.turnUsage.reasoning",
    "message.turnUsage.count",
    "duration.secondUnit",
    "duration.minuteUnit",
    "duration.hourUnit",
    "command.running",
    "command.failed",
    "command.done",
    "command.title",
    "row.running",
    "row.failed",
    "json.truncated",
    "clock.md",
    "clock.ymd",
];

/// Whether a string is one of the zh source-of-truth keys.
pub fn is_chat_key(key: &str) -> bool {
    ZH.iter().any(|(candidate, _)| *candidate == key)
}

/// Dictionary table for one shipped locale, in the source object's key order.
pub fn dictionary(locale: Locale) -> &'static [(&'static str, &'static str)] {
    match locale {
        Locale::En => &EN[..],
        Locale::Zh => &ZH[..],
        Locale::Ja => &JA[..],
        Locale::Es => &ES[..],
        Locale::Fr => &FR[..],
        Locale::De => &DE[..],
        Locale::Ru => &RU[..],
        Locale::Pt => &PT[..],
    }
}

fn raw_lookup(table: &[(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table
        .iter()
        .find_map(|(candidate, message)| (*candidate == key).then_some(*message))
}

/// Lookup in one exact dictionary without fallback.
pub fn lookup_exact(locale: Locale, key: &str) -> Option<&'static str> {
    raw_lookup(dictionary(locale), key)
}

/// Lookup with the client catalog's effective chain: active locale, English,
/// then zh as the key-set source of truth.
pub fn lookup(locale: Locale, key: &str) -> Option<&'static str> {
    lookup_exact(locale, key)
        .or_else(|| lookup_exact(Locale::En, key))
        .or_else(|| lookup_exact(Locale::Zh, key))
}

/// Translate a Chat key. Missing keys remain visibly development-shaped as
/// `chat:key`, matching the native chat locale facade used by the GPUI surface.
pub fn t(locale: Locale, key: &str) -> String {
    lookup(locale, key)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{NS}:{key}"))
}

/// Translate and substitute `{name}` placeholders in caller order. Replacement
/// is literal, not recursive, matching the web client's template substitution.
pub fn t_with(locale: Locale, key: &str, args: &[(&str, String)]) -> String {
    let mut message = t(locale, key);
    for (name, value) in args {
        message = message.replace(&format!("{{{name}}}"), value);
    }
    message
}

/// English plural key selection. Every shipped dictionary carries both the
/// `one` and `other` keys even when its grammar uses the same message.
pub fn plural_key(base: &str, count: u64) -> String {
    format!("{base}.{}", if count == 1 { "one" } else { "other" })
}

/// Register the namespace in the ui-prelude catalog shape consumed by native
/// localization bootstrap. The returned rows are owned catalog entries
/// `(namespace, locale, key, message)`.
pub fn catalog_rows() -> Vec<(&'static str, &'static str, &'static str, &'static str)> {
    let mut rows = Vec::with_capacity(ZH.len() * Locale::ALL.len());
    for locale in Locale::ALL {
        for (key, message) in dictionary(locale).iter().copied() {
            rows.push((NS, locale.code(), key, message));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zh_key_list_matches_source_table_exactly() {
        assert_eq!(CHAT_KEYS.len(), ZH.len());
        for (index, key) in CHAT_KEYS.iter().enumerate() {
            assert_eq!(ZH[index].0, *key);
        }
    }

    #[test]
    fn every_locale_has_the_complete_key_set() {
        for locale in Locale::ALL {
            let table = dictionary(locale);
            assert_eq!(table.len(), ZH.len(), "{}", locale.code());
            for (key, _) in ZH.iter() {
                assert!(table.iter().any(|(candidate, _)| candidate == key));
            }
        }
    }

    #[test]
    fn exact_copy_and_substitutions_are_preserved() {
        assert_eq!(t(Locale::En, "view.chat"), "Chat");
        assert_eq!(t(Locale::Zh, "view.chat"), "对话");
        assert_eq!(
            t_with(
                Locale::En,
                "chat.turnNavigation.turn",
                &[("turn", "7".into())],
            ),
            "Turn 7"
        );
    }
}
