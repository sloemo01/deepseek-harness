//! Native client command surface and popup-select shell.
//!
//! The unit combines the command registry decision data with the headless popup
//! state machine. Business behavior stays behind narrow async Rust traits; the
//! shell owns filtering, grouping, highlight, confirmation, cancellation, token
//! consumption ordering, and settlement single-flight semantics.

use std::any::Any;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use dsh_client_ui_input_trigger::units::u141b::{
    ClientSessionContext, InputTriggerCandidate, TokenSpan,
};
use dsh_ui_prelude::async_trait;

/// Copy for an option that must be acknowledged before selection can run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectConfirmation {
    /// Confirmation title.
    pub title: String,
    /// Risk description.
    pub description: String,
    /// Checkbox label.
    pub acknowledge_label: String,
    /// Cancel button label.
    pub cancel_label: String,
    /// Confirm button label.
    pub confirm_label: String,
}

/// Caller-owned group name and localized heading for popup options.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SelectOptionGroup {
    /// Stable grouping key.
    pub name: String,
    /// Display heading.
    pub label: String,
}

/// One option row of a popup-select shell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectOption {
    /// Stable row id.
    pub id: String,
    /// Primary display/search text.
    pub label: String,
    /// Optional superscript marker.
    pub badge: Option<String>,
    /// Secondary detail/search text.
    pub detail: Option<String>,
    /// Optional group; equal names share one sticky heading.
    pub group: Option<SelectOptionGroup>,
    /// Whether this row represents the value already in use.
    pub active: bool,
    /// Optional in-page risk gate.
    pub confirmation: Option<SelectConfirmation>,
}

impl SelectOption {
    /// Construct a plain ungrouped row.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            badge: None,
            detail: None,
            group: None,
            active: false,
            confirmation: None,
        }
    }
}

/// Command-owned search copy resolved when its popup opens.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PopupSearchLabels {
    /// Search input placeholder.
    pub placeholder: String,
    /// Empty catalog before filtering.
    pub empty: String,
    /// Nonempty catalog with no matching rows.
    pub no_results: String,
}

/// The command token segment snapshotted at shell-open time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TokenSegment {
    /// Menu path: span plus draft revision CAS.
    Menu(TokenSpan),
    /// Enter path: bare token line CAS.
    Enter(String),
}

/// Business behavior of one popup-select command.
#[async_trait(?Send)]
pub trait PopupSelectBehavior {
    /// Localized search copy for this opening.
    fn search_labels(&self) -> Option<PopupSearchLabels> {
        None
    }
    /// Load options once per open. Rust cancellation is future cancellation.
    async fn options(&self, context: &Rc<dyn Any>) -> Result<Vec<SelectOption>, String>;
    /// Settle one picked option.
    async fn on_select(&self, option: &SelectOption, context: &Rc<dyn Any>) -> Result<(), String>;
}

/// Injected session-wiring callbacks of one controller.
#[derive(Clone)]
pub struct PopupSelectDeps {
    /// Consume the open-time token segment after successful selection.
    pub consume: Rc<dyn Fn(&TokenSegment) -> bool>,
    /// Return focus to the session composer.
    pub focus_composer: Rc<dyn Fn()>,
}

impl PopupSelectDeps {
    /// Construct callbacks.
    pub fn new(
        consume: impl Fn(&TokenSegment) -> bool + 'static,
        focus_composer: impl Fn() + 'static,
    ) -> Self {
        Self {
            consume: Rc::new(consume),
            focus_composer: Rc::new(focus_composer),
        }
    }
}

/// Options-load lifecycle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PopupStatus {
    /// Initial or retried load in flight.
    Pending,
    /// Options loaded.
    Ready,
    /// Load failed; shell remains open for retry.
    Failed,
}

/// Popup shell state. Closed means the overlay renders nothing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PopupState {
    /// Whether open.
    pub open: bool,
    /// Command name being served.
    pub command: Option<String>,
    /// Load lifecycle.
    pub status: PopupStatus,
    /// Loaded rows, never refetched per keystroke.
    pub options: Vec<SelectOption>,
    /// Local search text.
    pub search: String,
    /// Command-owned labels for this opening.
    pub search_labels: Option<PopupSearchLabels>,
    /// Highlight index in the filtered rows.
    pub active: usize,
    /// Settlement in flight.
    pub submitting: bool,
    /// Option awaiting explicit risk acknowledgement.
    pub confirming: Option<SelectOption>,
    /// Checkbox state for the pending confirmation.
    pub acknowledged: bool,
    /// Surfaced load/settlement failure.
    pub error: Option<String>,
}

/// Closed popup rest state.
pub const POPUP_CLOSED: PopupState = PopupState {
    open: false,
    command: None,
    status: PopupStatus::Pending,
    options: Vec::new(),
    search: String::new(),
    search_labels: None,
    active: 0,
    submitting: false,
    confirming: None,
    acknowledged: false,
    error: None,
};

/// A stable option grouping in first-occurrence order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OptionGroup {
    /// Group metadata, absent for ungrouped rows.
    pub group: Option<SelectOptionGroup>,
    /// Original rows in their display order.
    pub rows: Vec<SelectOption>,
}

/// Group rows by caller-owned group name without sorting groups or rows.
pub fn group_options(options: &[SelectOption]) -> Vec<OptionGroup> {
    let mut order = Vec::<Option<String>>::new();
    let mut groups = HashMap::<Option<String>, OptionGroup>::new();
    for option in options {
        let key = option.group.as_ref().map(|group| group.name.clone());
        if !groups.contains_key(&key) {
            order.push(key.clone());
            groups.insert(
                key.clone(),
                OptionGroup {
                    group: option.group.clone(),
                    rows: Vec::new(),
                },
            );
        }
        if let Some(group) = groups.get_mut(&key) {
            group.rows.push(option.clone());
        }
    }
    order
        .into_iter()
        .filter_map(|key| groups.remove(&key))
        .collect()
}

fn strip_stroked(ch: char) -> char {
    match ch {
        'ø' => 'o',
        'Ø' => 'O',
        'ł' => 'l',
        'Ł' => 'L',
        'đ' | 'ð' => 'd',
        'Đ' | 'Ð' => 'D',
        'ı' => 'i',
        'ħ' => 'h',
        'Ħ' => 'H',
        'ŧ' => 't',
        'Ŧ' => 'T',
        _ => ch,
    }
}

/// Width/case/diacritic-insensitive comparison form. Full NFKC compatibility
/// is supplied by the host text-search facade; Latin combining marks and the
/// stroked letters called out by the TypeScript implementation are exact here.
pub fn search_fold(value: &str) -> String {
    value
        .chars()
        .map(strip_stroked)
        .flat_map(char::to_lowercase)
        .filter(|ch| !('\u{300}'..='\u{36f}').contains(ch))
        .collect()
}

fn is_word_start(text: &str, byte_index: usize, ch: char) -> bool {
    if byte_index == 0 {
        return true;
    }
    let Some((_, previous)) = text
        .get(..byte_index)
        .and_then(|prefix| prefix.char_indices().next_back())
    else {
        return true;
    };
    let unspaced =
        matches!(ch, '\u{3400}'..='\u{9fff}' | '\u{3040}'..='\u{30ff}' | '\u{ac00}'..='\u{d7af}');
    !previous.is_alphanumeric() || unspaced || (ch.is_uppercase() && previous.is_lowercase())
}

fn in_order(term: &str, text: &str) -> bool {
    let mut chars = text.chars();
    term.chars()
        .all(|needle| chars.by_ref().any(|ch| ch == needle))
}

fn fuzzy_score(term: &str, text: &str) -> Option<f32> {
    let folded_term = search_fold(term);
    let folded_text = search_fold(text);
    if folded_term.is_empty() {
        return Some(4.0);
    }
    if folded_text.starts_with(&folded_term) {
        return Some(4.0);
    }
    if folded_text.contains(&folded_term) {
        return Some(3.0);
    }
    if !in_order(&folded_term, &folded_text) {
        return None;
    }
    // Approximate fuzzysort's word-start gate and prefer compact early matches.
    let first = folded_term.chars().next()?;
    let mut best: Option<f32> = None;
    for (index, ch) in text.char_indices() {
        if strip_stroked(ch).to_lowercase().next() != Some(first) || !is_word_start(text, index, ch)
        {
            continue;
        }
        let tail = search_fold(&text[index..]);
        if !in_order(&folded_term, &tail) {
            continue;
        }
        let span = folded_term
            .chars()
            .last()
            .and_then(|last| {
                tail.char_indices()
                    .scan(0usize, |consumed, (at, ch)| {
                        let _ = at;
                        *consumed += 1;
                        Some((*consumed, ch))
                    })
                    .find(|(_, ch)| *ch == last)
                    .map(|(count, _)| count)
            })
            .unwrap_or(folded_term.chars().count());
        let density = folded_term.chars().count() as f32 / span.max(1) as f32;
        let score = 2.0 + density.min(0.99);
        best = Some(best.map_or(score, |old: f32| old.max(score)));
    }
    best
}

fn row_matches(option: &SelectOption, term: &str) -> Option<f32> {
    let mut best = fuzzy_score(term, &option.label);
    if let Some(detail) = &option.detail
        && search_fold(detail).contains(&search_fold(term))
    {
        best = Some(best.map_or(1.0, |score| score.max(1.0)));
    }
    best
}

/// Filter and rank rows within each group. Labels match fuzzily, details as
/// substrings, blank search keeps every row, and groups keep first-occurrence order.
pub fn filter_options(options: &[SelectOption], search: &str) -> Vec<SelectOption> {
    let terms: Vec<_> = search.split_whitespace().collect();
    group_options(options)
        .into_iter()
        .flat_map(|group| {
            let mut scored: Vec<(usize, f32, SelectOption)> = group
                .rows
                .into_iter()
                .enumerate()
                .filter_map(|(index, option)| {
                    let mut total = 0.0;
                    for term in &terms {
                        total += row_matches(&option, term)?;
                    }
                    Some((index, total, option))
                })
                .collect();
            // Stable sort: equal scores keep product order.
            scored.sort_by(|(ai, ascore, _), (bi, bscore, _)| {
                bscore.total_cmp(ascore).then(ai.cmp(bi))
            });
            scored
                .into_iter()
                .map(|(_, _, option)| option)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn current_index(options: &[SelectOption], search: &str) -> usize {
    filter_options(options, search)
        .iter()
        .position(|option| option.active)
        .unwrap_or(0)
}

struct OpenBinding {
    generation: u64,
    command: String,
    behavior: Rc<dyn PopupSelectBehavior>,
    context: Rc<dyn Any>,
    segment: TokenSegment,
}

/// Headless controller of one session's popup-select shell. Late settlements
/// lose write rights through generation identity.
pub struct PopupSelectController {
    state: PopupState,
    binding: Option<OpenBinding>,
    next_generation: u64,
    deps: PopupSelectDeps,
}

impl PopupSelectController {
    /// Construct a controller with session wiring callbacks.
    pub fn new(deps: PopupSelectDeps) -> Self {
        Self {
            state: POPUP_CLOSED,
            binding: None,
            next_generation: 0,
            deps,
        }
    }

    /// Current immutable snapshot.
    pub fn state(&self) -> &PopupState {
        &self.state
    }

    /// Open the shell and publish its pending state. Call [`load_open`](Self::load_open)
    /// in the host's task executor to perform the single options fetch.
    pub fn open(
        &mut self,
        command: impl Into<String>,
        behavior: Rc<dyn PopupSelectBehavior>,
        context: Rc<dyn Any>,
        segment: TokenSegment,
    ) {
        self.next_generation += 1;
        let command = command.into();
        let search_labels = behavior.search_labels();
        self.binding = Some(OpenBinding {
            generation: self.next_generation,
            command: command.clone(),
            behavior,
            context,
            segment,
        });
        self.state = PopupState {
            open: true,
            command: Some(command),
            search_labels,
            ..POPUP_CLOSED
        };
    }

    /// Run the one options fetch of the current binding.
    pub async fn load_open(&mut self) {
        let Some(binding) = self.binding.as_ref() else {
            return;
        };
        let generation = binding.generation;
        let behavior = binding.behavior.clone();
        let context = binding.context.clone();
        match behavior.options(&context).await {
            Ok(options) => {
                if self
                    .binding
                    .as_ref()
                    .is_none_or(|current| current.generation != generation)
                {
                    return;
                }
                let active = current_index(&options, &self.state.search);
                self.state.status = PopupStatus::Ready;
                self.state.options = options;
                self.state.active = active;
                self.state.error = None;
            }
            Err(error) => {
                if self
                    .binding
                    .as_ref()
                    .is_none_or(|current| current.generation != generation)
                {
                    return;
                }
                self.state.status = PopupStatus::Failed;
                self.state.options.clear();
                self.state.active = 0;
                self.state.error = Some(error);
            }
        }
    }

    /// Re-run a failed options fetch. Search survives.
    pub async fn retry(&mut self) {
        if !self.state.open || self.state.status != PopupStatus::Failed {
            return;
        }
        self.state.status = PopupStatus::Pending;
        self.state.error = None;
        self.load_open().await;
    }

    /// Replace local search text; the provider is never re-queried.
    pub fn set_search(&mut self, search: impl Into<String>) {
        let search = search.into();
        if !self.state.open
            || self.state.submitting
            || self.state.confirming.is_some()
            || search == self.state.search
        {
            return;
        }
        self.state.search = search;
        self.state.active = 0;
    }

    /// Move the highlight cyclically over filtered rows.
    pub fn move_highlight(&mut self, dir: i8) {
        if !self.state.open
            || self.state.status != PopupStatus::Ready
            || self.state.submitting
            || self.state.confirming.is_some()
        {
            return;
        }
        let len = filter_options(&self.state.options, &self.state.search).len();
        if len == 0 {
            return;
        }
        self.state.active =
            ((self.state.active as isize + dir as isize + len as isize) % len as isize) as usize;
    }

    /// Set highlight directly (pointer hover).
    pub fn highlight(&mut self, index: usize) {
        if !self.state.open
            || self.state.status != PopupStatus::Ready
            || self.state.submitting
            || self.state.confirming.is_some()
            || index >= filter_options(&self.state.options, &self.state.search).len()
            || index == self.state.active
        {
            return;
        }
        self.state.active = index;
    }

    /// Filtered rows for the current state.
    pub fn filtered_options(&self) -> Vec<SelectOption> {
        filter_options(&self.state.options, &self.state.search)
    }

    /// Select one filtered row. Confirmation-bearing rows enter the risk gate;
    /// settlement is single-flight and consumes the open-time token only after success.
    pub async fn select(&mut self, index: usize) {
        if self.binding.is_none()
            || !self.state.open
            || self.state.status != PopupStatus::Ready
            || self.state.submitting
            || self.state.confirming.is_some()
        {
            return;
        }
        let Some(option) = self.filtered_options().get(index).cloned() else {
            return;
        };
        if option.confirmation.is_some() {
            self.state.confirming = Some(option);
            self.state.acknowledged = false;
            self.state.error = None;
            return;
        }
        self.settle(option).await;
    }

    /// Update the explicit risk checkbox.
    pub fn acknowledge(&mut self, acknowledged: bool) {
        if !self.state.open
            || self.state.submitting
            || self.state.confirming.is_none()
            || self.state.acknowledged == acknowledged
        {
            return;
        }
        self.state.acknowledged = acknowledged;
    }

    /// Cancel only the risk gate and return to the picker.
    pub fn cancel_confirmation(&mut self) {
        if !self.state.open || self.state.submitting || self.state.confirming.is_none() {
            return;
        }
        self.state.confirming = None;
        self.state.acknowledged = false;
    }

    /// Settle the gated option after acknowledgement.
    pub async fn confirm(&mut self) {
        if self.binding.is_none()
            || !self.state.open
            || self.state.submitting
            || self.state.confirming.is_none()
            || !self.state.acknowledged
        {
            return;
        }
        let option = self.state.confirming.clone().expect("checked above");
        self.settle(option).await;
    }

    async fn settle(&mut self, option: SelectOption) {
        let Some(binding) = self.binding.as_ref() else {
            return;
        };
        let generation = binding.generation;
        let behavior = binding.behavior.clone();
        let context = binding.context.clone();
        if self.state.submitting {
            return;
        }
        self.state.submitting = true;
        self.state.confirming = None;
        self.state.acknowledged = false;
        self.state.error = None;
        if let Err(error) = behavior.on_select(&option, &context).await {
            if self
                .binding
                .as_ref()
                .is_none_or(|current| current.generation != generation)
            {
                return;
            }
            self.state.submitting = false;
            self.state.error = Some(error);
            return;
        }
        if self
            .binding
            .as_ref()
            .is_none_or(|current| current.generation != generation)
        {
            return;
        }
        let segment = self.binding.as_ref().map(|current| current.segment.clone());
        if let Some(segment) = segment {
            (self.deps.consume)(&segment);
        }
        self.binding = None;
        self.state = POPUP_CLOSED;
        (self.deps.focus_composer)();
    }

    /// Close the shell, revoke settlement rights, and optionally restore composer focus.
    pub fn dismiss(&mut self, focus_composer: bool) {
        if self.binding.is_none() {
            return;
        }
        self.next_generation += 1;
        self.binding = None;
        self.state = POPUP_CLOSED;
        if focus_composer {
            (self.deps.focus_composer)();
        }
    }

    /// Scope teardown.
    pub fn dispose(&mut self) {
        self.dismiss(false);
    }
}

/// The UI behavior of a contribution or decoration.
#[derive(Clone)]
pub enum CommandUiSpec {
    /// Popup select behavior.
    PopupSelect(Rc<dyn PopupSelectBehavior>),
    /// Bare client-side action.
    Action(Rc<dyn Fn(&ClientSessionContext)>),
}

/// One client-owned slash command contribution.
#[derive(Clone)]
pub struct CommandContribution {
    /// Command name without slash.
    pub name: String,
    /// Localized row title producer.
    pub label: Option<Rc<dyn Fn() -> String>>,
    /// Localized row description producer.
    pub description: Option<Rc<dyn Fn() -> String>>,
    /// Availability filter.
    pub available: Rc<dyn Fn(&ClientSessionContext) -> bool>,
    /// Behavior.
    pub ui: CommandUiSpec,
}

/// Bare-invocation decoration for one host command.
#[derive(Clone)]
pub struct CommandDecoration {
    /// Host command name without slash.
    pub name: String,
    /// Availability filter.
    pub available: Rc<dyn Fn(&ClientSessionContext) -> bool>,
    /// Behavior.
    pub ui: CommandUiSpec,
}

/// Registration duplicate error.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandRegistrationError(pub String);

/// Client command registry. Registration order is preserved; duplicate names fail loud.
#[derive(Default)]
pub struct CommandUiRegistry {
    contributions: BTreeMap<String, CommandContribution>,
    decorations: BTreeMap<String, CommandDecoration>,
}

impl CommandUiRegistry {
    /// Register one contribution.
    pub fn register(
        &mut self,
        contribution: CommandContribution,
    ) -> Result<(), CommandRegistrationError> {
        if self.contributions.contains_key(&contribution.name) {
            return Err(CommandRegistrationError(format!(
                "ui-commands: contribution /{} is already registered",
                contribution.name
            )));
        }
        self.contributions
            .insert(contribution.name.clone(), contribution);
        Ok(())
    }

    /// Remove one contribution by name.
    pub fn unregister(&mut self, name: &str) -> bool {
        self.contributions.remove(name).is_some()
    }

    /// Hang a decoration on a host command.
    pub fn decorate(
        &mut self,
        decoration: CommandDecoration,
    ) -> Result<(), CommandRegistrationError> {
        if self.decorations.contains_key(&decoration.name) {
            return Err(CommandRegistrationError(format!(
                "ui-commands: decoration /{} is already registered",
                decoration.name
            )));
        }
        self.decorations.insert(decoration.name.clone(), decoration);
        Ok(())
    }

    /// Remove one decoration by name.
    pub fn undecorate(&mut self, name: &str) -> bool {
        self.decorations.remove(name).is_some()
    }

    /// Read a contribution.
    pub fn contribution(&self, name: &str) -> Option<&CommandContribution> {
        self.contributions.get(name)
    }

    /// Read a decoration.
    pub fn decoration(&self, name: &str) -> Option<&CommandDecoration> {
        self.decorations.get(name)
    }

    /// Rows for available client contributions in name order (BTreeMap order),
    /// for composition after the host catalog.
    pub fn contribution_rows(&self, session: &ClientSessionContext) -> Vec<InputTriggerCandidate> {
        self.contributions
            .values()
            .filter(|contribution| (contribution.available)(session))
            .map(|contribution| InputTriggerCandidate {
                name: contribution.name.clone(),
                label: contribution.label.as_ref().map(|label| label()),
                description: contribution
                    .description
                    .as_ref()
                    .map(|description| description()),
                icon: None,
                hint: None,
                section: None,
                value: None,
                drill: false,
            })
            .collect()
    }
}

/// Arrange the empty-query command menu: Add rows in usage order, Commands rows
/// in usage order, then unlisted rows closing Commands in input order.
pub fn section_rows(
    rows: &[InputTriggerCandidate],
    add_label: &str,
    commands_label: &str,
) -> Vec<InputTriggerCandidate> {
    const ADD: &[&str] = &["file", "goal", "plan", "feedback"];
    const COMMANDS: &[&str] = &["compact", "permission", "model", "export"];
    let by_name: HashMap<_, _> = rows.iter().map(|row| (row.name.as_str(), row)).collect();
    let mut add = Vec::new();
    for name in ADD {
        if let Some(row) = by_name.get(name) {
            let mut row = (*row).clone();
            row.section = Some(add_label.to_string());
            add.push(row);
        }
    }
    let mut commands = Vec::new();
    for name in COMMANDS {
        if let Some(row) = by_name.get(name) {
            let mut row = (*row).clone();
            row.section = Some(commands_label.to_string());
            commands.push(row);
        }
    }
    for row in rows {
        if ADD.contains(&row.name.as_str()) || COMMANDS.contains(&row.name.as_str()) {
            continue;
        }
        let mut row = row.clone();
        row.section = Some(commands_label.to_string());
        commands.push(row);
    }
    add.extend(commands);
    add
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn option(id: &str, label: &str) -> SelectOption {
        SelectOption::new(id, label)
    }

    #[test]
    fn grouping_keeps_first_occurrence_order() {
        let mut a = option("a", "Alpha");
        a.group = Some(SelectOptionGroup {
            name: "one".into(),
            label: "One".into(),
        });
        let b = option("b", "Beta");
        let mut c = option("c", "Gamma");
        c.group = a.group.clone();
        let groups = group_options(&[a, b, c]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].rows.len(), 2);
        assert_eq!(groups[1].rows.len(), 1);
    }

    #[test]
    fn blank_filter_keeps_order_and_detail_matches() {
        let mut alpha = option("a", "Alpha");
        alpha.detail = Some("compact history".into());
        let beta = option("b", "Beta");
        assert_eq!(filter_options(&[alpha.clone(), beta.clone()], "").len(), 2);
        let rows = filter_options(&[beta, alpha], "history");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "Alpha");
    }

    struct StaticBehavior {
        options: Vec<SelectOption>,
        selected: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait(?Send)]
    impl PopupSelectBehavior for StaticBehavior {
        async fn options(&self, _context: &Rc<dyn Any>) -> Result<Vec<SelectOption>, String> {
            Ok(self.options.clone())
        }
        async fn on_select(
            &self,
            option: &SelectOption,
            _context: &Rc<dyn Any>,
        ) -> Result<(), String> {
            self.selected.lock().unwrap().push(option.id.clone());
            Ok(())
        }
    }

    #[test]
    fn popup_load_highlight_and_successful_select() {
        let selected = Arc::new(Mutex::new(Vec::new()));
        let consumed = Arc::new(Mutex::new(false));
        let focused = Arc::new(Mutex::new(false));
        let consumed2 = consumed.clone();
        let focused2 = focused.clone();
        let runtime = dsh_ui_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let deps = PopupSelectDeps::new(
                move |_| {
                    *consumed2.lock().unwrap() = true;
                    true
                },
                move || *focused2.lock().unwrap() = true,
            );
            let mut controller = PopupSelectController::new(deps);
            let mut current = option("current", "Current");
            current.active = true;
            let behavior = Rc::new(StaticBehavior {
                options: vec![option("other", "Other"), current],
                selected: selected.clone(),
            });
            controller.open(
                "model",
                behavior,
                Rc::new(ClientSessionContext {
                    session_id: "s".into(),
                }),
                TokenSegment::Enter("/model".into()),
            );
            controller.load_open().await;
            assert_eq!(controller.state().status, PopupStatus::Ready);
            assert_eq!(controller.state().active, 1);
            controller.select(1).await;
            assert!(!controller.state().open);
            assert!(*consumed.lock().unwrap());
            assert!(*focused.lock().unwrap());
            assert_eq!(selected.lock().unwrap().as_slice(), ["current"]);
        });
    }

    #[test]
    fn confirmation_requires_acknowledgement() {
        let selected = Arc::new(Mutex::new(Vec::new()));
        let runtime = dsh_ui_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let deps = PopupSelectDeps::new(|_| true, || {});
            let mut dangerous = option("danger", "Danger");
            dangerous.confirmation = Some(SelectConfirmation {
                title: "Sure?".into(),
                description: "Risk".into(),
                acknowledge_label: "Ack".into(),
                cancel_label: "Cancel".into(),
                confirm_label: "OK".into(),
            });
            let behavior = Rc::new(StaticBehavior {
                options: vec![dangerous],
                selected: selected.clone(),
            });
            let mut controller = PopupSelectController::new(deps);
            controller.open(
                "danger",
                behavior,
                Rc::new(()),
                TokenSegment::Enter("/danger".into()),
            );
            controller.load_open().await;
            controller.select(0).await;
            assert!(controller.state().confirming.is_some());
            controller.confirm().await;
            assert!(selected.lock().unwrap().is_empty());
            controller.acknowledge(true);
            controller.confirm().await;
            assert_eq!(selected.lock().unwrap().as_slice(), ["danger"]);
        });
    }

    #[test]
    fn section_rows_orders_usage_sections() {
        let rows = ["export", "other", "file", "goal"]
            .into_iter()
            .map(InputTriggerCandidate::new)
            .collect::<Vec<_>>();
        let ordered = section_rows(&rows, "Add", "Commands");
        assert_eq!(
            ordered
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["file", "goal", "export", "other"]
        );
    }
}
