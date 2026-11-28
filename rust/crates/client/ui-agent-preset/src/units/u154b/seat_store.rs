//! Hero-chip controller: which preset the NEXT session gets (`seat-store.ts`).
//!
//! The new-session screen has no session, so a pick is staged rather than
//! applied. It reaches a session when one becomes current and is still blank.
//! A flow that knows its preset before it starts passes it to session creation
//! instead, and its stage only drives the chip's display. The stage is
//! forgotten once applied.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::remote::AgentPresetsRemote;
use super::settings_store::{preset_options, read_roster};
use super::store::{SnapshotStore, completion};
use super::types::{AgentPresetOption, SessionId};

/// The Session fields the seat reads (`Pick<SessionSummary, 'id' | 'blank' | 'projectionValues'>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeatSession {
    pub id: SessionId,
    pub blank: bool,
    /// `projectionValues.agentPreset` when it is a string; `None` when absent,
    /// `null`, or of another type.
    pub agent_preset: Option<String>,
}

/// An explicit selection refusal; the Toast names `preset` and shows `reason`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionRefusal {
    pub preset: AgentPresetOption,
    pub reason: String,
}

/// The chip's error: a plain message, or an explicit refusal compared by
/// identity (`Rc::ptr_eq`) when the Toast acknowledges it.
#[derive(Clone, Debug)]
pub enum SeatError {
    Message(String),
    Refusal(Rc<SelectionRefusal>),
}

impl PartialEq for SeatError {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Message(a), Self::Message(b)) => a == b,
            (Self::Refusal(a), Self::Refusal(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// Hero-chip snapshot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentPresetSeatState {
    /// Presets the deployment supplies; empty means the chip renders nothing.
    pub options: Vec<AgentPresetOption>,
    /// The staged choice, empty until the roster loads.
    pub current: String,
    pub error: Option<SeatError>,
    pub busy: bool,
    /// One-shot cue that the chip should introduce itself; cleared by `introduced()`.
    pub introduce: bool,
}

/// One-shot preset choice shared across the unbound and Provider-bound seats.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentPresetStage {
    /// Preset awaiting application; `None` means no staged choice.
    pub id: Option<String>,
    /// Whether the receiving chip should announce the applied choice once.
    pub introduce: bool,
}

/// Shared stage handle.
pub type SharedStage = Rc<RefCell<AgentPresetStage>>;

/// How one attempt to hand a staged preset to the current Session settled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentPresetApplyOutcome {
    /// The Host committed the staged preset.
    Applied,
    /// The stage waits for a Session to appear.
    Staged,
    /// Busy, already composed, started, Host settled elsewhere, or no stage.
    Unchanged,
    /// The Host refused; carries the bare cause.
    Refused(String),
}

/// The current Session the hero is about to hand over to.
pub type CurrentSession = Rc<dyn Fn() -> Option<SeatSession>>;

struct Inner {
    store: SnapshotStore<AgentPresetSeatState>,
    remote: Rc<dyn AgentPresetsRemote>,
    current_session: CurrentSession,
    staged: SharedStage,
    fallback: RefCell<String>,
    load_generation: Cell<u64>,
    pending_selection: RefCell<Option<completion::Waiter>>,
}

/// Stages the next session's preset and applies it when one appears.
#[derive(Clone)]
pub struct AgentPresetSeatController {
    inner: Rc<Inner>,
}

fn preset_of(session: &SeatSession) -> Option<String> {
    session.agent_preset.clone()
}

impl AgentPresetSeatController {
    /// A seat over `remote.agentPresets`, a current-session reader, and the shared stage.
    pub fn new(
        remote: Rc<dyn AgentPresetsRemote>,
        current_session: CurrentSession,
        staged: SharedStage,
    ) -> Self {
        Self {
            inner: Rc::new(Inner {
                store: SnapshotStore::new(AgentPresetSeatState::default()),
                remote,
                current_session,
                staged,
                fallback: RefCell::new(String::new()),
                load_generation: Cell::new(0),
                pending_selection: RefCell::new(None),
            }),
        }
    }

    /// Chip snapshot the renderer subscribes to.
    pub fn store(&self) -> &SnapshotStore<AgentPresetSeatState> {
        &self.inner.store
    }

    /// Whether two handles are the same seat.
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }

    fn clear_stage(&self) {
        *self.inner.staged.borrow_mut() = AgentPresetStage::default();
    }

    /// Read the roster and open the chip on the Host-effective default. Only
    /// the newest of overlapping reads publishes; a pending refusal survives.
    pub async fn load(&self) {
        let generation = self.inner.load_generation.get() + 1;
        self.inner.load_generation.set(generation);
        let roster = read_roster(&*self.inner.remote).await;
        if generation != self.inner.load_generation.get() {
            return;
        }
        let error = self.inner.store.snapshot().error.clone();
        let presets = match roster {
            Ok(roster) => roster.presets,
            Err(message) => {
                if !matches!(error, Some(SeatError::Refusal(_))) {
                    self.inner
                        .store
                        .update(|s| s.error = Some(SeatError::Message(message)));
                }
                return;
            }
        };
        let fallback = presets
            .iter()
            .find(|preset| preset.is_default)
            .or(presets.first())
            .map(|preset| preset.id.clone())
            .unwrap_or_default();
        *self.inner.fallback.borrow_mut() = fallback.clone();
        let session = (self.inner.current_session)();
        let stage = self.inner.staged.borrow().clone();
        // Staged pick first, then the composition the current session already
        // carries, then the Host-effective default.
        let current = stage.id.unwrap_or_else(|| match &session {
            None => fallback,
            Some(session) => preset_of(session).unwrap_or_default(),
        });
        self.inner.store.update(|s| {
            s.options = preset_options(&presets);
            s.current = current;
            s.error = match error {
                Some(SeatError::Refusal(refusal)) => Some(SeatError::Refusal(refusal)),
                _ => None,
            };
            s.introduce = stage.introduce;
        });
        self.apply().await;
    }

    /// Stage one preset, applying it immediately when a blank session is current.
    pub async fn select(&self, id: &str) -> AgentPresetApplyOutcome {
        if self.inner.store.snapshot().busy {
            return AgentPresetApplyOutcome::Unchanged;
        }
        self.stage(id, false);
        self.apply().await
    }

    /// Stage a pick WITHOUT the immediate apply, for a flow that starts the
    /// receiving session afterwards (the Creator entry). `introduce` asks the
    /// chip to announce itself on the session it lands on.
    pub fn stage(&self, id: &str, introduce: bool) {
        *self.inner.staged.borrow_mut() = AgentPresetStage {
            id: Some(id.to_owned()),
            introduce,
        };
        self.inner.store.update(|s| {
            s.current = id.to_owned();
            s.error = None;
            s.introduce = introduce;
        });
    }

    /// Acknowledge a displayed refusal without dismissing a newer attempt: the
    /// error degrades to its plain reason only while it is still this refusal.
    pub fn dismiss_refusal(&self, refusal: &SeatError) {
        let SeatError::Refusal(dismissed) = refusal else {
            return;
        };
        let still = matches!(&self.inner.store.snapshot().error,
            Some(SeatError::Refusal(current)) if Rc::ptr_eq(current, dismissed));
        if still {
            let reason = dismissed.reason.clone();
            self.inner
                .store
                .update(|s| s.error = Some(SeatError::Message(reason)));
        }
    }

    /// The exact blank Session a Settings action may bring along.
    pub fn blank_session_id(&self) -> Option<SessionId> {
        (self.inner.current_session)()
            .filter(|s| s.blank)
            .map(|s| s.id)
    }

    /// Apply a Settings choice only if its captured Session is still current
    /// and blank after any pending selection settles. Returns the Host refusal.
    pub async fn sync_blank_session(&self, expected: &SessionId, id: &str) -> Option<String> {
        loop {
            let pending = self.inner.pending_selection.borrow().clone();
            match pending {
                Some(waiter) => {
                    let _ = waiter.await;
                }
                None => break,
            }
        }
        match (self.inner.current_session)() {
            Some(session) if session.blank && &session.id == expected => {}
            _ => return None,
        }
        self.stage(id, false);
        match self.apply().await {
            AgentPresetApplyOutcome::Refused(reason) => Some(reason),
            _ => None,
        }
    }

    /// Acknowledge the introduction cue once the chip has played it.
    pub fn introduced(&self) {
        if !self.inner.store.snapshot().introduce {
            return;
        }
        self.inner.staged.borrow_mut().introduce = false;
        self.inner.store.update(|s| s.introduce = false);
    }

    /// Hand the staged choice to the current session, if one can take it.
    /// Called by `select()` and by whoever observes the session list moving.
    pub async fn apply(&self) -> AgentPresetApplyOutcome {
        if self.inner.store.snapshot().busy {
            return AgentPresetApplyOutcome::Unchanged;
        }
        let staged = self.inner.staged.borrow().id.clone();
        let session = (self.inner.current_session)();
        let Some(staged) = staged else {
            let current = match &session {
                None => self.inner.fallback.borrow().clone(),
                Some(session) => preset_of(session).unwrap_or_default(),
            };
            if current != self.inner.store.snapshot().current {
                self.inner.store.update(|s| s.current = current);
            }
            return AgentPresetApplyOutcome::Unchanged;
        };
        let Some(session) = session else {
            return AgentPresetApplyOutcome::Staged;
        };
        // A started session's history was produced under its own composition.
        if !session.blank || preset_of(&session).as_deref() == Some(staged.as_str()) {
            self.clear_stage();
            return AgentPresetApplyOutcome::Unchanged;
        }
        let (resolve, waiter) = completion::new();
        *self.inner.pending_selection.borrow_mut() = Some(waiter);
        self.clear_stage();
        self.inner.store.update(|s| {
            s.busy = true;
            s.error = None;
        });
        let outcome = match self.inner.remote.select(&session.id, &staged).await {
            Ok(settled) => {
                let current = self
                    .inner
                    .staged
                    .borrow()
                    .id
                    .clone()
                    .unwrap_or_else(|| settled.clone());
                self.inner.store.update(|s| s.current = current);
                if settled == staged {
                    AgentPresetApplyOutcome::Applied
                } else {
                    AgentPresetApplyOutcome::Unchanged
                }
            }
            Err(error) => {
                // Prefer the bare cause; the Toast already names the rejected preset.
                let reason = error
                    .details
                    .get("reason")
                    .and_then(|r| r.as_str())
                    .map_or(error.message, str::to_owned);
                let snapshot = self.inner.store.snapshot();
                let preset = snapshot
                    .options
                    .iter()
                    .find(|option| option.id == staged)
                    .cloned()
                    .unwrap_or_else(|| AgentPresetOption::bare(staged.clone()));
                let current = self
                    .inner
                    .staged
                    .borrow()
                    .id
                    .clone()
                    .or_else(|| preset_of(&session))
                    .unwrap_or_default();
                let refusal = Rc::new(SelectionRefusal {
                    preset,
                    reason: reason.clone(),
                });
                self.inner.store.update(|s| {
                    s.error = Some(SeatError::Refusal(refusal));
                    s.current = current;
                });
                AgentPresetApplyOutcome::Refused(reason)
            }
        };
        *self.inner.pending_selection.borrow_mut() = None;
        self.inner.store.update(|s| s.busy = false);
        let _ = resolve.send(());
        outcome
    }
}
