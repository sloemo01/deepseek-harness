//! Native input-trigger pipeline core.
//!
//! This unit owns the trigger grammar, menu state machine, source roster, and
//! provider-facing contracts of the TypeScript slash/reference pipeline. The
//! reducer is pure and total; orchestration types use narrow async traits so a
//! GPUI shell can drive them without exposing JavaScript, React, or Cordis.

use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use dsh_ui_prelude::async_trait;

/// Trigger character a source binds to.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TriggerChar {
    /// Slash command trigger.
    Slash,
    /// File/session reference trigger.
    At,
}

impl TriggerChar {
    /// User-visible character.
    pub fn as_char(self) -> char {
        match self {
            Self::Slash => '/',
            Self::At => '@',
        }
    }
}

impl fmt::Display for TriggerChar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_char().encode_utf8(&mut [0; 4]))
    }
}

/// Trigger availability tier derived from the input phase.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuardTier {
    /// `/` and `@` are live.
    Plain,
    /// `/` is claimed by command mode; `@` remains live.
    Claimed,
    /// No trigger is live.
    Frozen,
}

/// Guard input for detection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TriggerGuard {
    /// Availability tier.
    pub tier: GuardTier,
}

/// Where the trigger token sits in the draft.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TriggerPosition {
    /// The first non-whitespace content begins with this token.
    Leading,
    /// The token occurs later in the draft.
    Inline,
}

/// Pick path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PickVia {
    /// Candidate was picked from the menu.
    Menu,
    /// Leading token was completed with Space.
    Space,
    /// Draft was adjudicated with Enter.
    Enter,
}

/// Settling pick or in-place drill.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PickAction {
    /// Resolve the candidate.
    Pick,
    /// Refine the query in place.
    Drill,
}

/// Pick-time draft span guarded by the input revision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenSpan {
    /// Byte offset of the trigger character.
    pub start: usize,
    /// Byte offset of the caret at detection time.
    pub end: usize,
    /// Draft revision used for compare-and-swap mutation.
    pub draft_rev: u64,
}

/// A detected trigger token under the caret.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TriggerHit {
    /// Trigger character.
    pub trigger: TriggerChar,
    /// Text between the trigger character and the caret.
    pub query: String,
    /// True only for an open quoted `@file` token.
    pub quoted: bool,
    /// Leading or inline placement.
    pub position: TriggerPosition,
    /// Token span; detection stamps revision zero and the input shell replaces it.
    pub span: TokenSpan,
}

/// Leading glyph token of one menu candidate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputTriggerCandidateIcon {
    /// File glyph.
    File,
    /// Folder glyph.
    Folder,
    /// Session glyph.
    Session,
}

/// One menu candidate. Pure display data — no behavior declaration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InputTriggerCandidate {
    /// Identity, exact-match key, and first search key.
    pub name: String,
    /// Display title; the name itself when absent.
    pub label: Option<String>,
    /// Explanatory second line.
    pub description: Option<String>,
    /// Reference glyph token. Custom icons are supplied by GPUI render bindings,
    /// not by this serializable candidate model.
    pub icon: Option<InputTriggerCandidateIcon>,
    /// Trailing keyboard/command hint.
    pub hint: Option<String>,
    /// Visual section heading shared by adjacent candidates.
    pub section: Option<String>,
    /// Opaque source-owned pick payload.
    pub value: Option<String>,
    /// Whether Tab/chevron drills instead of settling.
    pub drill: bool,
}

impl InputTriggerCandidate {
    /// Construct a candidate carrying only its mandatory identity.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            label: None,
            description: None,
            icon: None,
            hint: None,
            section: None,
            value: None,
            drill: false,
        }
    }

    /// Effective display title.
    pub fn display_label(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }

    /// Whether the label differs beyond letter case and therefore needs the trailing alias.
    pub fn needs_alias(&self) -> bool {
        self.label
            .as_deref()
            .is_some_and(|label| !label.eq_ignore_ascii_case(&self.name))
    }
}

/// One crumb of a source menu header.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InputTriggerCrumb {
    /// Rendered text of this step.
    pub label: String,
    /// Opaque source-owned pick payload.
    pub value: String,
    /// The step currently shown; rendered unclickable.
    pub current: bool,
}

/// Structured reference inserted by a source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReferenceInsert {
    /// Owning source name.
    pub source: String,
    /// Owner-scoped reference id.
    pub reference: String,
    /// Chip/display label.
    pub label: String,
    /// Optional chip glyph.
    pub appearance: Option<InputTriggerCandidateIcon>,
    /// Clipboard/persistence projection.
    pub clipboard_text: String,
}

/// Serialized non-text submission envelope visible to enter adjudication.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SubmitEnvelope {
    /// Number of attachments accompanying the draft.
    pub attachments: usize,
}

/// Candidate request passed to a source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CandidateRequest {
    /// Query between trigger and caret.
    pub query: String,
    /// Whether the active `@file` token is open quoted.
    pub quoted: bool,
    /// Leading or inline placement.
    pub position: TriggerPosition,
    /// Whether this menu was opened or re-scoped by drill.
    pub drilled: bool,
}

/// Header request passed to a source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HeaderRequest {
    /// Query between trigger and caret.
    pub query: String,
    /// Whether the active `@file` token is open quoted.
    pub quoted: bool,
    /// Whether this menu was opened or re-scoped by drill.
    pub drilled: bool,
}

/// Stable session projection handed to trigger providers.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ClientSessionContext {
    /// Stable session identity.
    pub session_id: String,
}

/// Everything a source receives on pick.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InputTriggerPick {
    /// Picked candidate.
    pub candidate: InputTriggerCandidate,
    /// Stable session projection.
    pub session: ClientSessionContext,
    /// Leading or inline placement.
    pub position: TriggerPosition,
    /// Pick path.
    pub via: PickVia,
    /// Settling or drill action.
    pub action: PickAction,
    /// Span snapshot for compare-and-swap mutation.
    pub span: TokenSpan,
}

/// Command-mode credential supplied by one source. The submit closure belongs
/// to the provider implementation and is represented by its opaque handle here.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandClaim {
    /// Catalog command name without the leading slash.
    pub name: String,
    /// Command spelling followed by its argument separator.
    pub token: String,
    /// Composer hint.
    pub hint: Option<String>,
    /// Whether the command accepts attachments.
    pub attachments: bool,
}

/// Result of trigger-source adjudication.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PickOutcome {
    /// Enter command mode.
    Claim(CommandClaim),
    /// Insert a structured reference chip.
    Insert(ReferenceInsert),
    /// Insert ordinary completion text; `continue` keeps completion open.
    Text {
        /// Text replacing the token span.
        text: String,
        /// Keep completion open after insertion.
        continue_completion: bool,
    },
    /// The source handled the gesture itself.
    Handled,
}

/// Menu group state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MenuGroup {
    /// Source name.
    pub source: String,
    /// False when candidate section rows own visible labeling.
    pub show_group_title: bool,
    /// Settlement status.
    pub status: MenuGroupStatus,
    /// Candidate rows.
    pub items: Vec<InputTriggerCandidate>,
}

/// Settlement status of one group.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuGroupStatus {
    /// Fetch in flight; retained rows are stale-while-revalidate display data.
    Pending,
    /// Generation settled.
    Ready,
}

/// Highlight position.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MenuHighlight {
    /// Source group.
    pub source: String,
    /// Item index inside the group.
    pub index: usize,
}

/// Menu state: one group per source; empty ready groups auto-close the menu.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MenuState {
    /// Whether the menu is open.
    pub open: bool,
    /// Authoritative hit copied into the current generation.
    pub hit: Option<TriggerHit>,
    /// Monotonic per-hit generation.
    pub generation: u64,
    /// Source groups in menu order.
    pub groups: Vec<MenuGroup>,
    /// Shared keyboard/pointer highlight.
    pub highlight: Option<MenuHighlight>,
}

/// Closed rest state with generation zero.
pub const MENU_CLOSED: MenuState = MenuState {
    open: false,
    hit: None,
    generation: 0,
    groups: Vec::new(),
    highlight: None,
};

/// Menu reduction events.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MenuEvent {
    /// New hit (or close when absent).
    Hit(Option<TriggerHit>),
    /// One source settled for a generation.
    SourceSettled {
        /// Generation being settled.
        generation: u64,
        /// Source name.
        source: String,
        /// Candidate rows.
        items: Vec<InputTriggerCandidate>,
    },
    /// One source failed for a generation.
    SourceFailed {
        /// Generation being settled.
        generation: u64,
        /// Source name.
        source: String,
    },
    /// Move highlight cyclically.
    Move {
        /// +1 down, -1 up.
        dir: i8,
    },
    /// Park highlight under the pointer.
    Hover {
        /// Source name.
        source: String,
        /// Item index.
        index: usize,
    },
    /// Explicit close.
    Close,
}

fn is_word_char(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn prev_char(text: &str, index: usize) -> Option<(usize, char)> {
    text.get(..index)?
        .chars()
        .next_back()
        .map(|ch| (index - ch.len_utf8(), ch))
}

fn first_non_whitespace(text: &str) -> Option<usize> {
    text.char_indices()
        .find(|(_, ch)| !ch.is_whitespace())
        .map(|(index, _)| index)
}

fn token_position(draft: &str, start: usize) -> TriggerPosition {
    if first_non_whitespace(draft) == Some(start) {
        TriggerPosition::Leading
    } else {
        TriggerPosition::Inline
    }
}

/// Extract an `@path` or `@"path with spaces` token at the cursor. An `@`
/// inside another token, such as an email address, is not a completion trigger.
/// Offsets are UTF-8 byte offsets in Rust; the visual token semantics match the
/// TypeScript UTF-16 grammar for the same Unicode text.
pub fn active_at_token(line: &str, cursor_col: usize) -> Option<(usize, String, bool)> {
    let cursor = floor_char_boundary(line, cursor_col);
    let before = line.get(..cursor)?;
    for (at_index, _) in before.char_indices().rev().filter(|&(_, ch)| ch == '@') {
        let boundary =
            at_index == 0 || prev_char(before, at_index).is_some_and(|(_, ch)| ch.is_whitespace());
        if !boundary {
            continue;
        }
        let after_at = at_index + 1;
        if before
            .get(after_at..)
            .is_some_and(|rest| rest.starts_with('"'))
        {
            let query_start = after_at + 1;
            let query = before.get(query_start..)?;
            if !query.contains('"') {
                return Some((at_index, query.to_string(), true));
            }
        }
        let query = before.get(after_at..)?;
        if !query.chars().any(char::is_whitespace) && !query.starts_with('"') {
            return Some((at_index, query.to_string(), false));
        }
    }
    None
}

/// Word-boundary rule for slash: start, whitespace, or punctuation opens a
/// trigger; URL scheme separators and the second slash of `//` stay dead.
fn boundary_ok(draft: &str, index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let Some((prev_index, prev)) = prev_char(draft, index) else {
        return true;
    };
    if prev.is_whitespace() {
        return true;
    }
    if is_word_char(prev) {
        return false;
    }
    if prev == '/' {
        return false;
    }
    if prev == ':' {
        if let Some((_, before_colon)) = prev_char(draft, prev_index) {
            if !before_colon.is_whitespace() {
                return false;
            }
        }
    }
    true
}

/// Detect a trigger token at the caret under the guard tier.
pub fn detect_trigger(draft: &str, caret: usize, guard: TriggerGuard) -> Option<TriggerHit> {
    if guard.tier == GuardTier::Frozen {
        return None;
    }
    let caret = floor_char_boundary(draft, caret);
    if let Some((start, query, quoted)) = active_at_token(draft, caret) {
        return Some(TriggerHit {
            trigger: TriggerChar::At,
            query,
            quoted,
            position: token_position(draft, start),
            span: TokenSpan {
                start,
                end: caret,
                draft_rev: 0,
            },
        });
    }
    let mut index = caret;
    while let Some((slash_index, ch)) = prev_char(draft, index) {
        if ch.is_whitespace() {
            return None;
        }
        if ch != '/' {
            index = slash_index;
            continue;
        }
        if guard.tier != GuardTier::Claimed && boundary_ok(draft, slash_index) {
            return Some(TriggerHit {
                trigger: TriggerChar::Slash,
                query: draft.get(slash_index + 1..caret)?.to_string(),
                quoted: false,
                position: token_position(draft, slash_index),
                span: TokenSpan {
                    start: slash_index,
                    end: caret,
                    draft_rev: 0,
                },
            });
        }
        index = slash_index;
    }
    None
}

/// Replace the group roster with pending groups in menu order.
pub fn seed_groups(state: &MenuState, sources: &[(String, bool)]) -> MenuState {
    MenuState {
        groups: sources
            .iter()
            .map(|(source, show_group_title)| MenuGroup {
                source: source.clone(),
                show_group_title: *show_group_title,
                status: MenuGroupStatus::Pending,
                items: Vec::new(),
            })
            .collect(),
        highlight: None,
        ..state.clone()
    }
}

fn closed(state: &MenuState) -> MenuState {
    if state.open || state.hit.is_some() || !state.groups.is_empty() || state.highlight.is_some() {
        MenuState {
            open: false,
            hit: None,
            generation: state.generation,
            groups: Vec::new(),
            highlight: None,
        }
    } else {
        state.clone()
    }
}

fn first_highlight(groups: &[MenuGroup]) -> Option<MenuHighlight> {
    groups
        .iter()
        .find(|group| group.status == MenuGroupStatus::Ready && !group.items.is_empty())
        .map(|group| MenuHighlight {
            source: group.source.clone(),
            index: 0,
        })
}

fn valid_highlight(highlight: &MenuHighlight, groups: &[MenuGroup]) -> Option<MenuHighlight> {
    let group = groups
        .iter()
        .find(|group| group.source == highlight.source)?;
    (group.status == MenuGroupStatus::Ready && highlight.index < group.items.len())
        .then(|| highlight.clone())
}

fn positions(groups: &[MenuGroup]) -> Vec<MenuHighlight> {
    let mut out = Vec::new();
    for group in groups {
        if group.status != MenuGroupStatus::Ready {
            continue;
        }
        for index in 0..group.items.len() {
            out.push(MenuHighlight {
                source: group.source.clone(),
                index,
            });
        }
    }
    out
}

fn all_ready_empty(groups: &[MenuGroup]) -> bool {
    groups
        .iter()
        .all(|group| group.status == MenuGroupStatus::Ready && group.items.is_empty())
}

/// Pure menu reducer. Stale/no-op events return an equal state; callers can
/// skip republishing by equality. Generation fencing, auto-close, stale rows,
/// and shared pointer/keyboard highlight semantics match the TypeScript reducer.
pub fn menu_reduce(state: &MenuState, event: MenuEvent) -> MenuState {
    match event {
        MenuEvent::Hit(hit) => {
            let Some(hit) = hit else { return closed(state) };
            MenuState {
                open: true,
                hit: Some(hit),
                generation: state.generation + 1,
                groups: state
                    .groups
                    .iter()
                    .cloned()
                    .map(|mut group| {
                        group.status = MenuGroupStatus::Pending;
                        group
                    })
                    .collect(),
                highlight: state.highlight.clone(),
            }
        }
        MenuEvent::SourceSettled {
            generation,
            source,
            items,
        } => {
            if !state.open || generation != state.generation {
                return state.clone();
            }
            let Some(index) = state.groups.iter().position(|group| group.source == source) else {
                return state.clone();
            };
            let mut groups = state.groups.clone();
            groups[index].status = MenuGroupStatus::Ready;
            groups[index].items = items;
            if all_ready_empty(&groups) {
                return closed(state);
            }
            let highlight = state
                .highlight
                .as_ref()
                .and_then(|highlight| valid_highlight(highlight, &groups))
                .or_else(|| first_highlight(&groups));
            MenuState {
                groups,
                highlight,
                ..state.clone()
            }
        }
        MenuEvent::SourceFailed { generation, source } => {
            if !state.open || generation != state.generation {
                return state.clone();
            }
            if !state.groups.iter().any(|group| group.source == source) {
                return state.clone();
            }
            let groups: Vec<_> = state
                .groups
                .iter()
                .filter(|group| group.source != source)
                .cloned()
                .collect();
            if groups.is_empty() || all_ready_empty(&groups) {
                return closed(state);
            }
            let highlight = state
                .highlight
                .as_ref()
                .and_then(|highlight| valid_highlight(highlight, &groups))
                .or_else(|| first_highlight(&groups));
            MenuState {
                groups,
                highlight,
                ..state.clone()
            }
        }
        MenuEvent::Move { dir } => {
            if !state.open {
                return state.clone();
            }
            let positions = positions(&state.groups);
            if positions.is_empty() {
                return state.clone();
            }
            let at = state.highlight.as_ref().and_then(|highlight| {
                positions.iter().position(|position| {
                    position.source == highlight.source && position.index == highlight.index
                })
            });
            let next_index = match at {
                None if dir >= 0 => 0,
                None => positions.len() - 1,
                Some(at) => {
                    let len = positions.len() as isize;
                    ((at as isize + dir as isize + len) % len) as usize
                }
            };
            let next = positions[next_index].clone();
            if state.highlight.as_ref() == Some(&next) {
                state.clone()
            } else {
                MenuState {
                    highlight: Some(next),
                    ..state.clone()
                }
            }
        }
        MenuEvent::Hover { source, index } => {
            if !state.open {
                return state.clone();
            }
            let target = MenuHighlight { source, index };
            let Some(target) = valid_highlight(&target, &state.groups) else {
                return state.clone();
            };
            if state.highlight.as_ref() == Some(&target) {
                state.clone()
            } else {
                MenuState {
                    highlight: Some(target),
                    ..state.clone()
                }
            }
        }
        MenuEvent::Close => closed(state),
    }
}

/// Exact-name lookup in one source's ready group.
pub fn exact_match<'a>(
    groups: &'a [MenuGroup],
    source: &str,
    name: &str,
) -> Option<&'a InputTriggerCandidate> {
    let group = groups.iter().find(|group| group.source == source)?;
    if group.status != MenuGroupStatus::Ready {
        return None;
    }
    group.items.iter().find(|candidate| candidate.name == name)
}

/// Trigger-source behavior. Providers are narrow Rust implementations; the
/// JS compatibility bridge adapts legacy JavaScript providers behind this trait.
#[async_trait(?Send)]
pub trait InputTriggerSource {
    /// Trigger character.
    fn trigger(&self) -> TriggerChar;
    /// Menu group label; unique per trigger.
    fn name(&self) -> &str;
    /// Menu order; lower is higher. Default zero.
    fn order(&self) -> i32 {
        0
    }
    /// Whether the source-title row renders. Default true.
    fn show_group_title(&self) -> bool {
        true
    }
    /// Discover candidates.
    async fn candidates(
        &self,
        session: &ClientSessionContext,
        request: &CandidateRequest,
    ) -> Result<Vec<InputTriggerCandidate>, String>;
    /// Synchronous breadcrumb header.
    fn header(
        &self,
        _session: &ClientSessionContext,
        _request: &HeaderRequest,
    ) -> Option<Vec<InputTriggerCrumb>> {
        None
    }
    /// Resolve one menu pick.
    fn on_pick(&self, pick: &InputTriggerPick) -> Option<PickOutcome>;
    /// Synchronous space-time adjudication over hot state.
    fn match_space(&self, _session: &ClientSessionContext, _token: &str) -> Option<PickOutcome> {
        None
    }
    /// Enter-time adjudication.
    async fn match_enter(
        &self,
        _session: &ClientSessionContext,
        _line: &str,
        _envelope: SubmitEnvelope,
    ) -> Result<Option<PickOutcome>, String> {
        Ok(None)
    }
    /// Restore-time command-claim resolution.
    async fn match_claim(
        &self,
        _session: &ClientSessionContext,
        _token: &str,
    ) -> Result<Option<CommandClaim>, String> {
        Ok(None)
    }
    /// Scope-birth prewarm hook.
    fn warm(&self, _session: &ClientSessionContext) {}
    /// Hot synchronous reference lexicon.
    fn lexicon(&self, _session: &ClientSessionContext) -> Option<Vec<String>> {
        None
    }
    /// Open a reference preview without mutating the draft.
    fn open_reference(&self, _session: &ClientSessionContext, _reference: &str) -> bool {
        false
    }
    /// Clipboard projection for one reference when the source owns a codec.
    fn clipboard_text(&self, reference: &str) -> Option<String> {
        let _ = reference;
        None
    }
    /// Model serialization for one reference when the source owns a codec.
    async fn serialize_reference(&self, _reference: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// Registration handle for one source.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct InputTriggerSourceRegistration {
    /// Trigger character.
    pub trigger: TriggerChar,
    /// Source name.
    pub name: String,
    /// Registration sequence.
    pub sequence: usize,
}

struct SourceRecord {
    source: Rc<dyn InputTriggerSource>,
    sequence: usize,
}

/// Stateless root source roster. Registration order is adjudication order;
/// menu rosters additionally sort by source order.
#[derive(Default)]
pub struct InputTriggerRegistry {
    records: Vec<SourceRecord>,
}

impl InputTriggerRegistry {
    /// Register one source; duplicate trigger/name pairs fail loud.
    pub fn register(
        &mut self,
        source: Rc<dyn InputTriggerSource>,
    ) -> Result<InputTriggerSourceRegistration, String> {
        let trigger = source.trigger();
        let name = source.name().to_string();
        if self
            .records
            .iter()
            .any(|record| record.source.trigger() == trigger && record.source.name() == name)
        {
            return Err(format!(
                "slash source \"{}{name}\" is already registered",
                trigger.as_char()
            ));
        }
        let sequence = self.records.len();
        self.records.push(SourceRecord { source, sequence });
        Ok(InputTriggerSourceRegistration {
            trigger,
            name,
            sequence,
        })
    }

    /// Dispose one registration; stale handles are no-ops.
    pub fn unregister(&mut self, registration: &InputTriggerSourceRegistration) -> bool {
        let before = self.records.len();
        self.records.retain(|record| {
            !(record.sequence == registration.sequence
                && record.source.trigger() == registration.trigger
                && record.source.name() == registration.name)
        });
        before != self.records.len()
    }

    /// Sources for one trigger in menu order.
    pub fn sources(&self, trigger: TriggerChar) -> Vec<Rc<dyn InputTriggerSource>> {
        let mut sources: Vec<_> = self
            .records
            .iter()
            .filter(|record| record.source.trigger() == trigger)
            .map(|record| record.source.clone())
            .collect();
        sources.sort_by_key(|source| source.order());
        sources
    }

    /// All sources in registration order (the adjudication order).
    pub fn all(&self) -> Vec<Rc<dyn InputTriggerSource>> {
        self.records
            .iter()
            .map(|record| record.source.clone())
            .collect()
    }

    /// Seed data accepted by [`seed_groups`].
    pub fn menu_seed(&self, trigger: TriggerChar) -> Vec<(String, bool)> {
        self.sources(trigger)
            .iter()
            .map(|source| (source.name().to_string(), source.show_group_title()))
            .collect()
    }

    /// First synchronous Space claimant in registration order.
    pub fn match_space(&self, session: &ClientSessionContext, token: &str) -> Option<PickOutcome> {
        let trigger = match token.chars().next()? {
            '/' => TriggerChar::Slash,
            '@' => TriggerChar::At,
            _ => return None,
        };
        for source in self.records.iter().map(|record| &record.source) {
            if source.trigger() != trigger {
                continue;
            }
            if let Some(outcome) = source.match_space(session, token) {
                return Some(outcome);
            }
        }
        None
    }

    /// Aggregate hot reference lexicons by trigger in registration order.
    pub fn lexicon(&self, session: &ClientSessionContext) -> BTreeMap<TriggerChar, Vec<String>> {
        let mut rolls = BTreeMap::new();
        for source in self.records.iter().map(|record| &record.source) {
            if let Some(names) = source.lexicon(session) {
                rolls
                    .entry(source.trigger())
                    .or_insert_with(Vec::new)
                    .extend(names);
            }
        }
        rolls
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: TriggerGuard = TriggerGuard {
        tier: GuardTier::Plain,
    };
    const CLAIMED: TriggerGuard = TriggerGuard {
        tier: GuardTier::Claimed,
    };
    const FROZEN: TriggerGuard = TriggerGuard {
        tier: GuardTier::Frozen,
    };

    fn at_end(draft: &str) -> Option<TriggerHit> {
        detect_trigger(draft, draft.len(), PLAIN)
    }

    fn hit(query: &str) -> TriggerHit {
        TriggerHit {
            trigger: TriggerChar::Slash,
            query: query.into(),
            quoted: false,
            position: TriggerPosition::Leading,
            span: TokenSpan {
                start: 0,
                end: query.len() + 1,
                draft_rev: 7,
            },
        }
    }

    fn item(name: &str) -> InputTriggerCandidate {
        InputTriggerCandidate::new(name)
    }

    fn open_two() -> MenuState {
        menu_reduce(
            &seed_groups(
                &MENU_CLOSED,
                &[("command".into(), true), ("skill".into(), true)],
            ),
            MenuEvent::Hit(Some(hit(""))),
        )
    }

    #[test]
    fn slash_word_boundaries() {
        assert_eq!(at_end("/goal").unwrap().query, "goal");
        assert_eq!(at_end(" /goal").unwrap().query, "goal");
        assert_eq!(at_end("x /goal").unwrap().query, "goal");
        assert_eq!(at_end("(/goal").unwrap().query, "goal");
        assert!(at_end("x/goal").is_none());
        assert!(at_end("https://example.com/x").is_none());
        assert!(at_end("foo://bar").is_none());
        assert_eq!(
            at_end("say /goal").unwrap().position,
            TriggerPosition::Inline
        );
        assert_eq!(
            at_end("\n/goal").unwrap().position,
            TriggerPosition::Leading
        );
    }

    #[test]
    fn guard_tiers() {
        assert!(detect_trigger("/goal", 5, FROZEN).is_none());
        assert!(detect_trigger("/goal", 5, CLAIMED).is_none());
        assert!(detect_trigger("@README", 7, CLAIMED).is_some());
    }

    #[test]
    fn at_plain_and_quoted_grammar() {
        let plain = at_end("@README.md").unwrap();
        assert_eq!(plain.trigger, TriggerChar::At);
        assert_eq!(plain.query, "README.md");
        assert!(!plain.quoted);
        assert!(at_end("user@host").is_none());
        let quoted = at_end("@\"docs/a file").unwrap();
        assert_eq!(quoted.query, "docs/a file");
        assert!(quoted.quoted);
        assert_eq!(quoted.span.start, 0);
    }

    #[test]
    fn menu_settles_highlight_and_moves_cyclically() {
        let mut state = open_two();
        state = menu_reduce(
            &state,
            MenuEvent::SourceSettled {
                generation: 1,
                source: "command".into(),
                items: vec![item("goal"), item("model")],
            },
        );
        assert_eq!(
            state.highlight,
            Some(MenuHighlight {
                source: "command".into(),
                index: 0
            })
        );
        state = menu_reduce(&state, MenuEvent::Move { dir: 1 });
        assert_eq!(
            state.highlight,
            Some(MenuHighlight {
                source: "command".into(),
                index: 1
            })
        );
        state = menu_reduce(&state, MenuEvent::Move { dir: -1 });
        assert_eq!(
            state.highlight,
            Some(MenuHighlight {
                source: "command".into(),
                index: 0
            })
        );
    }

    #[test]
    fn stale_generation_is_dropped_and_empty_ready_autocloses() {
        let mut state = open_two();
        let stale = menu_reduce(
            &state,
            MenuEvent::SourceSettled {
                generation: 99,
                source: "command".into(),
                items: vec![item("goal")],
            },
        );
        assert_eq!(stale, state);
        state = menu_reduce(
            &state,
            MenuEvent::SourceSettled {
                generation: 1,
                source: "command".into(),
                items: vec![],
            },
        );
        state = menu_reduce(
            &state,
            MenuEvent::SourceSettled {
                generation: 1,
                source: "skill".into(),
                items: vec![],
            },
        );
        assert!(!state.open);
        assert!(state.groups.is_empty());
    }

    #[test]
    fn refinement_keeps_rows_but_marks_pending() {
        let mut state = open_two();
        state = menu_reduce(
            &state,
            MenuEvent::SourceSettled {
                generation: 1,
                source: "command".into(),
                items: vec![item("goal")],
            },
        );
        state = menu_reduce(&state, MenuEvent::Hit(Some(hit("g"))));
        assert_eq!(state.groups[0].status, MenuGroupStatus::Pending);
        assert_eq!(state.groups[0].items.len(), 1);
        assert_eq!(state.generation, 2);
    }

    #[test]
    fn exact_match_requires_ready_group() {
        let groups = vec![MenuGroup {
            source: "command".into(),
            show_group_title: true,
            status: MenuGroupStatus::Pending,
            items: vec![item("goal")],
        }];
        assert!(exact_match(&groups, "command", "goal").is_none());
    }
}
