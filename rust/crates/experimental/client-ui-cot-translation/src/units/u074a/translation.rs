//! Sequential paragraph translation for one expanded reasoning disclosure.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use dsh_experimental_translator::units::u075b::{TranslationProvider, TranslationRequest};
use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde::{Deserialize, Serialize};

use super::abort::{AbortController, AbortSignal};
use super::types::is_js_whitespace_unit;

/// One source fragment and its untranslated separator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fragment {
    pub text: String,
    pub suffix: String,
    pub complete: bool,
}

/// Display-only result retained while this reasoning disclosure is mounted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationState {
    pub text: String,
    pub pending: bool,
    pub failed: bool,
}

/// Explicit provider and resolved target language used by every fragment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationSelection {
    pub provider: TranslationProvider,
    pub target_language: String,
}

/// Cancellation-aware callback supplied by the Remote consumer.
pub type TranslateText = Arc<
    dyn Fn(TranslationRequest, AbortSignal) -> BoxFuture<'static, Result<String, String>>
        + Send
        + Sync,
>;

/// Component-local display-state publication callback.
pub type PublishTranslation = Arc<dyn Fn(TranslationState) + Send + Sync>;

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn string_from_units(units: &[u16]) -> String {
    String::from_utf16(units).expect("UTF-16 fragmentation never splits a surrogate pair")
}

fn is_high_surrogate(unit: u16) -> bool {
    (0xd800..=0xdbff).contains(&unit)
}

/// Find `/\r?\n(?:[\t ]*\r?\n)+/` in UTF-16 units at or after `from`.
fn find_blank_line_separator(units: &[u16], from: usize) -> Option<(usize, usize)> {
    'positions: for start in from..units.len() {
        let mut at = start;
        if units[at] == b'\r' as u16 {
            if units.get(at + 1) == Some(&(b'\n' as u16)) {
                at += 2;
            } else {
                continue;
            }
        } else if units[at] == b'\n' as u16 {
            at += 1;
        } else {
            continue;
        }

        let mut groups = 0usize;
        loop {
            let group_start = at;
            while matches!(units.get(at), Some(unit) if *unit == b'\t' as u16 || *unit == b' ' as u16)
            {
                at += 1;
            }
            if units.get(at) == Some(&(b'\r' as u16)) && units.get(at + 1) == Some(&(b'\n' as u16))
            {
                at += 2;
                groups += 1;
            } else if units.get(at) == Some(&(b'\n' as u16)) {
                at += 1;
                groups += 1;
            } else {
                at = group_start;
                break;
            }
        }
        if groups > 0 {
            return Some((start, at));
        }
        // The regex engine advances one position after a failed or successful
        // candidate. A successful candidate already returned above.
        continue 'positions;
    }
    None
}

/// JavaScript `/\s+\S*$/` over one bounded fragment: the first position of its
/// last whitespace run, or none when the fragment contains no whitespace.
fn trailing_whitespace_run(units: &[u16]) -> Option<usize> {
    let last = units
        .iter()
        .rposition(|unit| is_js_whitespace_unit(*unit))?;
    let mut start = last;
    while start > 0 && is_js_whitespace_unit(units[start - 1]) {
        start -= 1;
    }
    Some(start)
}

fn leading_whitespace_len(units: &[u16]) -> usize {
    units
        .iter()
        .take_while(|unit| is_js_whitespace_unit(**unit))
        .count()
}

/// Split reasoning into completed paragraphs and request-sized fragments.
///
/// Indexes and limits are UTF-16 code units, exactly like the TypeScript
/// string operations. A cut before a leading surrogate is moved one unit
/// earlier so every emitted fragment is valid Unicode and no pair is split.
pub fn reasoning_fragments(text: &str, running: bool, max_text_chars: usize) -> Vec<Fragment> {
    let units = utf16(text);
    let mut result = Vec::new();
    let mut start = 0usize;
    loop {
        let separator = find_blank_line_separator(&units, start);
        let end = separator.map(|(index, _)| index).unwrap_or(units.len());
        let mut remaining = units[start..end].to_vec();
        while max_text_chars > 1 && remaining.len() > max_text_chars {
            let mut cut = max_text_chars;
            if cut > 0 && is_high_surrogate(remaining[cut - 1]) {
                cut -= 1;
            }
            if let Some(whitespace) = trailing_whitespace_run(&remaining[..cut]) {
                if whitespace > 0 {
                    cut = whitespace;
                }
            }
            let source = string_from_units(&remaining[..cut]);
            remaining.drain(..cut);
            let suffix_len = leading_whitespace_len(&remaining);
            let suffix = string_from_units(&remaining[..suffix_len]);
            remaining.drain(..suffix_len);
            result.push(Fragment {
                text: source,
                suffix,
                complete: true,
            });
        }
        result.push(Fragment {
            text: string_from_units(&remaining),
            suffix: separator
                .map(|(separator_start, separator_end)| {
                    string_from_units(&units[separator_start..separator_end])
                })
                .unwrap_or_default(),
            complete: separator.is_some() || !running,
        });
        let Some((_, separator_end)) = separator else {
            return result;
        };
        start = separator_end;
    }
}

#[derive(Debug)]
struct TranslationInner {
    fragments: Vec<Fragment>,
    cache: HashMap<String, String>,
    pending: bool,
    failed: bool,
}

/// One lifecycle controller owns cancellation, request ordering, and stale-result exclusion.
pub struct ReasoningTranslation {
    controller: AbortController,
    signal: AbortSignal,
    inner: Arc<Mutex<TranslationInner>>,
    selection: TranslationSelection,
    max_text_chars: usize,
    translate: TranslateText,
    publish: PublishTranslation,
}

impl ReasoningTranslation {
    pub fn new(
        selection: TranslationSelection,
        max_text_chars: usize,
        translate: TranslateText,
        publish: PublishTranslation,
    ) -> Self {
        let controller = AbortController::new();
        Self {
            signal: controller.signal(),
            controller,
            inner: Arc::new(Mutex::new(TranslationInner {
                fragments: Vec::new(),
                cache: HashMap::new(),
                pending: false,
                failed: false,
            })),
            selection,
            max_text_chars,
            translate,
            publish,
        }
    }

    /// Adopt the current source and enqueue newly completed fragments.
    pub fn update(&self, text: &str, running: bool) {
        {
            let mut inner = self.inner.lock().expect("translation state poisoned");
            inner.fragments = reasoning_fragments(text, running, self.max_text_chars);
        }
        self.emit();
        self.run();
    }

    /// Retry untranslated fragments after a failed request.
    pub fn retry(&self) {
        self.inner
            .lock()
            .expect("translation state poisoned")
            .failed = false;
        self.run();
    }

    /// Abort the disclosure's requests and suppress all later publications.
    pub fn dispose(&self) {
        self.controller.abort("translation disclosure disposed");
    }

    pub fn is_disposed(&self) -> bool {
        self.signal.is_aborted()
    }

    pub fn state(&self) -> TranslationState {
        let inner = self.inner.lock().expect("translation state poisoned");
        project_state(&inner)
    }

    fn emit(&self) {
        if self.is_disposed() {
            return;
        }
        let state = self.state();
        (self.publish)(state);
    }

    fn run(&self) {
        {
            let mut inner = self.inner.lock().expect("translation state poisoned");
            if inner.pending
                || inner.failed
                || self.is_disposed()
                || next_fragment(&inner).is_none()
            {
                return;
            }
            inner.pending = true;
        }
        self.emit();

        let inner = self.inner.clone();
        let signal = self.signal.clone();
        let selection = self.selection.clone();
        let translate = self.translate.clone();
        let publish = self.publish.clone();
        tokio::spawn(async move {
            loop {
                let next = {
                    let guard = inner.lock().expect("translation state poisoned");
                    next_fragment(&guard)
                };
                let Some(text) = next else {
                    break;
                };
                let request = TranslationRequest {
                    text: text.clone(),
                    target_language: selection.target_language.clone(),
                    source_language: None,
                    provider: Some(selection.provider),
                    session_id: None,
                };
                let result = translate(request, signal.clone()).await;
                if signal.is_aborted() {
                    break;
                }
                match result {
                    Ok(translated) => {
                        {
                            let mut guard = inner.lock().expect("translation state poisoned");
                            guard.cache.insert(text, translated);
                        }
                        emit_locked(&inner, &publish, &signal);
                    }
                    Err(_) => {
                        inner.lock().expect("translation state poisoned").failed = true;
                        break;
                    }
                }
            }
            {
                inner.lock().expect("translation state poisoned").pending = false;
            }
            emit_locked(&inner, &publish, &signal);
        });
    }
}

fn next_fragment(inner: &TranslationInner) -> Option<String> {
    inner
        .fragments
        .iter()
        .find(|fragment| {
            fragment.complete
                && !fragment.text.trim().is_empty()
                && !inner.cache.contains_key(&fragment.text)
        })
        .map(|fragment| fragment.text.clone())
}

fn project_state(inner: &TranslationInner) -> TranslationState {
    let text = inner
        .fragments
        .iter()
        .map(|fragment| {
            let content = if fragment.complete {
                inner.cache.get(&fragment.text).unwrap_or(&fragment.text)
            } else {
                &fragment.text
            };
            let mut combined = content.clone();
            combined.push_str(&fragment.suffix);
            combined
        })
        .collect::<String>();
    TranslationState {
        text,
        pending: inner.pending,
        failed: inner.failed,
    }
}

fn emit_locked(
    inner: &Arc<Mutex<TranslationInner>>,
    publish: &PublishTranslation,
    signal: &AbortSignal,
) {
    if signal.is_aborted() {
        return;
    }
    let state = {
        let guard = inner.lock().expect("translation state poisoned");
        project_state(&guard)
    };
    publish(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn fixture(
        max_text_chars: usize,
    ) -> (
        Arc<ReasoningTranslation>,
        Arc<Mutex<Vec<TranslationState>>>,
        Arc<Mutex<Vec<String>>>,
    ) {
        let states = Arc::new(Mutex::new(Vec::new()));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let publish_states = states.clone();
        let publish: PublishTranslation = Arc::new(move |state| {
            publish_states.lock().unwrap().push(state);
        });
        let request_log = requests.clone();
        let translate: TranslateText = Arc::new(move |request, _| {
            let text = request.text.clone();
            request_log.lock().unwrap().push(text.clone());
            Box::pin(async move { Ok(format!("译:{text}")) })
        });
        (
            Arc::new(ReasoningTranslation::new(
                TranslationSelection {
                    provider: TranslationProvider::Google,
                    target_language: "zh".into(),
                },
                max_text_chars,
                translate,
                publish,
            )),
            states,
            requests,
        )
    }

    async fn settle() {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    }

    #[test]
    fn whitespace_is_exact_and_chunks_are_unicode_safe() {
        for text in [
            "abcdefgh",
            "hello world again",
            "A😀B😀C😀",
            "AB😀CD",
            "first\r\n \r\nsecond",
            "  leading   trailing  ",
        ] {
            let parts = reasoning_fragments(text, false, 3);
            assert_eq!(
                parts
                    .iter()
                    .map(|part| format!("{}{}", part.text, part.suffix))
                    .collect::<String>(),
                text
            );
            for part in parts {
                assert!(part.text.encode_utf16().count() <= 3, "{part:?}");
            }
        }
    }

    #[tokio::test]
    async fn translates_only_completed_content() {
        for (text, running, expected) in [
            ("", true, vec![]),
            ("unfinished", true, vec![]),
            ("settled", false, vec!["settled"]),
            ("First\n\nTail", true, vec!["First"]),
            ("First\r\n \r\nSecond", false, vec!["First", "Second"]),
            (" \n\n", false, vec![]),
        ] {
            let (controller, _states, requests) = fixture(4000);
            controller.update(text, running);
            settle().await;
            assert_eq!(*requests.lock().unwrap(), expected);
            controller.dispose();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn long_streaming_chunks_complete_before_tail() {
        let (controller, states, requests) = fixture(4);
        controller.update("abcdefghij", true);
        for _ in 0..50 {
            if states
                .lock()
                .unwrap()
                .last()
                .is_some_and(|state| !state.pending)
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        assert_eq!(
            states.lock().unwrap().last().unwrap().text,
            "译:abcd译:efghij"
        );
        assert_eq!(*requests.lock().unwrap(), vec!["abcd", "efgh"]);
        controller.update("abcdefghij", false);
        for _ in 0..50 {
            if requests.lock().unwrap().len() == 3 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        assert_eq!(requests.lock().unwrap()[2], "ij");
        controller.dispose();
    }

    #[tokio::test]
    async fn failure_requires_explicit_retry_and_redacts_errors() {
        let calls = Arc::new(AtomicUsize::new(0));
        let states = Arc::new(Mutex::new(Vec::new()));
        let publish_states = states.clone();
        let publish: PublishTranslation = Arc::new(move |state| {
            publish_states.lock().unwrap().push(state);
        });
        let calls_translate = calls.clone();
        let translate: TranslateText = Arc::new(move |request, _| {
            let count = calls_translate.fetch_add(1, Ordering::SeqCst);
            let text = request.text.clone();
            Box::pin(async move {
                if count == 0 {
                    Err("sensitive provider response".to_owned())
                } else {
                    Ok(format!("译:{text}"))
                }
            })
        });
        let controller = ReasoningTranslation::new(
            TranslationSelection {
                provider: TranslationProvider::Google,
                target_language: "zh".into(),
            },
            4000,
            translate,
            publish,
        );
        controller.update("First", false);
        for _ in 0..50 {
            if states
                .lock()
                .unwrap()
                .last()
                .is_some_and(|state| state.failed)
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        assert!(states.lock().unwrap().last().unwrap().failed);
        controller.update("First\n\nSecond", false);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(
            !format!("{:?}", states.lock().unwrap()).contains("sensitive"),
            "provider details must never publish"
        );
        controller.retry();
        for _ in 0..100 {
            if states.lock().unwrap().last().is_some_and(|state| {
                state.text == "译:First\n\n译:Second" && !state.failed && !state.pending
            }) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        assert_eq!(
            states.lock().unwrap().last().unwrap().text,
            "译:First\n\n译:Second"
        );
        controller.dispose();
    }

    #[tokio::test]
    async fn disposal_aborts_and_suppresses_late_publication() {
        let states = Arc::new(Mutex::new(Vec::new()));
        let publish_states = states.clone();
        let publish: PublishTranslation = Arc::new(move |state| {
            publish_states.lock().unwrap().push(state);
        });
        let translate: TranslateText = Arc::new(move |_request, signal| {
            Box::pin(async move {
                signal.cancelled().await;
                Ok("late".to_owned())
            })
        });
        let controller = ReasoningTranslation::new(
            TranslationSelection {
                provider: TranslationProvider::Google,
                target_language: "zh".into(),
            },
            4000,
            translate,
            publish,
        );
        controller.update("First", false);
        settle().await;
        let count = states.lock().unwrap().len();
        controller.dispose();
        controller.update("Second", false);
        controller.retry();
        settle().await;
        assert_eq!(states.lock().unwrap().len(), count);
    }
}
