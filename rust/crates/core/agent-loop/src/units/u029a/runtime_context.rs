//! Dynamic runtime-context snapshot projection, ported exactly from
//! `packages/core/agent-loop/src/runtime-context.ts`.
//!
//! The oracle projection tracks the last retained runtime-context snapshot
//! through the session surface: it restores once from committed history, then
//! follows `user/message` commits and replacement surface events. Session
//! infrastructure lives outside this unit, so the port exposes the same state
//! machine behind explicit observation methods; the integration owning the
//! session feed calls them in event order.

use dsh_prelude::serde::{Deserialize, Serialize};

/// One named contribution that formed a runtime-context snapshot.
///
/// The dedupe comparison is deep JSON equality over the whole contributions
/// array, independent of the rendered reminder wording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ContextSnapshotSection {
    pub name: String,
    pub text: String,
}

/// Literal reminder used when no runtime context remains.
pub const RUNTIME_CONTEXT_CLEARED: &str = "<system-reminder>\nCurrent runtime context: none. Earlier runtime-context snapshots no longer apply.\n</system-reminder>";

const INITIAL_INTRO: &str = "The following information describes your current session:";
const REPLACEMENT_INTRO: &str = "The following information describes your current session. It replaces earlier versions of this context, including any retained in conversation summaries.";

/// Whether `c` is whitespace under the JavaScript `\s` regex class, which the
/// oracle's escape expression uses (Unicode `White_Space` plus U+FEFF).
fn is_js_whitespace(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// Escape every case-insensitive `</system-reminder\s*>` closing tag so
/// runtime text cannot terminate its wrapper, exactly matching the oracle's
/// `/<\/system-reminder\s*>/gi` replacement `<\` + `tag.slice(1)`.
pub fn escape_system_reminder_text(text: &str) -> String {
    const TAG: &str = "</system-reminder";
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0usize;
    let mut pos = 0usize;
    while pos < text.len() {
        // A match can only start at an ASCII `<`, which is always a char boundary.
        if bytes[pos] == b'<' && matches_ascii_ci(&text[pos..], TAG) {
            let tail_start = pos + TAG.len();
            let mut end = tail_start;
            let mut matched = None;
            for c in text[tail_start..].chars() {
                if is_js_whitespace(c) {
                    end += c.len_utf8();
                } else if c == '>' {
                    matched = Some(end + 1);
                    break;
                } else {
                    break;
                }
            }
            if let Some(end) = matched {
                // `<\` plus the match minus its first byte, exactly `tag.slice(1)`.
                out.push_str(&text[copied..pos]);
                out.push_str("<\\");
                out.push_str(&text[pos + 1..end]);
                copied = end;
                pos = end;
                continue;
            }
        }
        pos += text[pos..].chars().next().map_or(1, |c| c.len_utf8());
    }
    out.push_str(&text[copied..]);
    out
}

/// ASCII case-insensitive prefix test. The regex tags are pure ASCII, and the
/// oracle's `/i` matching is indistinguishable from ASCII folding for them.
fn matches_ascii_ci(haystack: &str, tag: &str) -> bool {
    let haystack = haystack.as_bytes();
    let tag = tag.as_bytes();
    haystack.len() >= tag.len()
        && haystack[..tag.len()]
            .iter()
            .zip(tag)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

/// The candidate user message `RuntimeContextProjection.project` returns:
/// exact reminder text plus the structured contributions the message source
/// carries (`{ kind: 'runtime-context', form: 'snapshot', sections }`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedReminder {
    pub text: String,
    pub sections: Vec<ContextSnapshotSection>,
}

/// What the projection retained of the last committed owned snapshot.
#[derive(Debug, Clone, PartialEq)]
enum Retained {
    /// No runtime-context snapshot has ever committed in this session.
    NeverExisted,
    /// A snapshot existed but a replacement surface event displaced it.
    Displaced,
    /// The newest visible owned snapshot. `sections` is `None` for older
    /// messages that omit the structured snapshot contributions.
    Visible {
        seq: u64,
        sections: Option<Vec<ContextSnapshotSection>>,
    },
}

impl Default for Retained {
    fn default() -> Self {
        Retained::NeverExisted
    }
}

/// Tracks the last retained runtime-context snapshot without owning its commit.
///
/// Port of `RuntimeContextProjection`. The constructor scan and the event
/// subscription of the oracle become explicit methods here:
/// [`RuntimeContextProjection::restore`], [`RuntimeContextProjection::observe_committed`],
/// and [`RuntimeContextProjection::observe_replacement`].
#[derive(Debug, Clone, Default)]
pub struct RuntimeContextProjection {
    retained: Retained,
}

impl RuntimeContextProjection {
    /// A projection that has never observed a snapshot.
    pub fn new() -> Self {
        Self::default()
    }

    /// Restore projection state once from committed history, scanning owned
    /// runtime-context user messages from the newest backward.
    ///
    /// `events_newest_first` yields `(seq, sections)` for each owned
    /// runtime-context `user/message` in newest-first order, where `sections`
    /// is `None` for legacy messages without structured contributions.
    /// `on_surface` reports whether a seq is still a surface node. The scan
    /// stops at the first visible snapshot, matching the oracle exactly:
    /// finding only displaced owned messages leaves `Displaced` state.
    pub fn restore<I, F>(events_newest_first: I, on_surface: F) -> Self
    where
        I: IntoIterator<Item = (u64, Option<Vec<ContextSnapshotSection>>)>,
        F: Fn(u64) -> bool,
    {
        let mut projection = Self::new();
        for (seq, sections) in events_newest_first {
            if matches!(projection.retained, Retained::NeverExisted) {
                projection.retained = Retained::Displaced;
            }
            if on_surface(seq) {
                projection.retained = Retained::Visible { seq, sections };
                break;
            }
        }
        projection
    }

    /// Follow one committed owned runtime-context `user/message`.
    pub fn observe_committed(&mut self, seq: u64, sections: Option<Vec<ContextSnapshotSection>>) {
        self.retained = Retained::Visible { seq, sections };
    }

    /// Follow one replacement surface event covering `source_event_seqs`.
    pub fn observe_replacement(&mut self, source_event_seqs: &[u64]) {
        if let Retained::Visible { seq, .. } = self.retained
            && source_event_seqs.contains(&seq)
        {
            self.retained = Retained::Displaced;
        }
    }

    /// Create an uncommitted reminder only when the retained value differs.
    ///
    /// The first snapshot omits supersession; later snapshots also override
    /// facts retained in compaction summaries. Proposals do not advance
    /// committed state. The escape applies to the joined body, exactly as the
    /// oracle's single `.replace` over the joined sections.
    pub fn project(&self, sections: &[ContextSnapshotSection]) -> Option<ProjectedReminder> {
        let previous: Option<&Vec<ContextSnapshotSection>> = match &self.retained {
            Retained::Visible { sections, .. } => sections.as_ref(),
            _ => None,
        };
        if matches!(self.retained, Retained::NeverExisted) && sections.is_empty() {
            return None;
        }
        if previous.is_some_and(|p| p.as_slice() == sections) {
            return None;
        }
        let intro = if matches!(self.retained, Retained::NeverExisted) {
            INITIAL_INTRO
        } else {
            REPLACEMENT_INTRO
        };
        let joined = sections
            .iter()
            .map(|section| section.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        let body = escape_system_reminder_text(&joined);
        let text = if sections.is_empty() {
            RUNTIME_CONTEXT_CLEARED.to_owned()
        } else {
            format!("<system-reminder>\n{intro}\n\n{body}\n</system-reminder>")
        };
        Some(ProjectedReminder {
            text,
            sections: sections.to_vec(),
        })
    }
}

/// Exact runtime-context reminder text for already-rendered context sections.
///
/// Retained from the first shallow port for compatibility; new code should use
/// [`RuntimeContextProjection`], which owns the dedupe and intro wording.
pub fn runtime_context_snapshot_text(sections: &[String], had_previous: bool) -> String {
    if sections.is_empty() {
        return RUNTIME_CONTEXT_CLEARED.to_owned();
    }
    let intro = if had_previous {
        REPLACEMENT_INTRO
    } else {
        INITIAL_INTRO
    };
    let joined = sections
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n\n");
    let body = escape_system_reminder_text(&joined);
    format!("<system-reminder>\n{intro}\n\n{body}\n</system-reminder>")
}
