//! Port of the completion-delivery controller in `apply`: the state machine
//! deciding which settlements reach the owning agent, in which form, and
//! through which delivery (wake followup or injection), plus notice
//! withdrawal, released-read suppression, and the consecutive-wake budget.
//!
//! Cross-lane services (the jobs registry, the agent registry, inboxes) are
//! narrow inputs and outputs here: every decision this plugin owns is made
//! inside this state machine; integration only supplies facts (owner status,
//! the consuming read) and performs the effects (followup/inject, inbox
//! removal) the machine decides.

use std::collections::{HashMap, HashSet};

use super::notice::{completion_summary, fit_completion_notice, inline_completion_notice};
use super::{CompletionDelivery, JobSettleCause, ResolvedConfig, SettledEvent, ToolJobsEvent};

/// Opaque identity of one agent instance. Keyed by exact instance, not
/// session, so a same-session replacement starts with a full wake budget —
/// the `WeakMap<Agent, number>` semantics of the TypeScript original.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AgentToken(pub u64);

/// A completion notice not yet logged; see `pending` in `apply`.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingNotice {
    pub owner: String,
    pub message_id: String,
    /// Whether the notice carries `held`; otherwise `job_output` returns it.
    pub inline: bool,
    /// The consuming read taken at settlement, absent when the read stayed in the registry.
    pub held: Option<String>,
}

/// How one delivery reaches its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryKind {
    /// `owner.followup(message)`: opens a turn on an idle owner.
    Followup,
    /// `owner.inject(message)`: waits in a busy owner's next-step inbox.
    Inject,
}

/// One settlement delivery the integration layer performs: the notice text
/// and source summary exactly as the model receives them.
#[derive(Debug, Clone, PartialEq)]
pub struct SettlementDelivery {
    /// Owning session.
    pub owner: String,
    /// The job this delivery announces.
    pub job_id: String,
    /// The complete notice text of the single text block.
    pub text: String,
    /// The `notice` form's collapsed-row summary.
    pub summary: String,
    /// The message source kind, always `tool-jobs` with form `notice`.
    pub kind: DeliveryKind,
}

/// What the integration layer must do for one settlement no caller collected.
#[derive(Debug, Clone, PartialEq)]
pub enum SettlementPlan {
    /// No agent is registered for the owner, or the settlement is a teardown:
    /// no reader is left, deliver nothing.
    Drop,
    /// Deliver this notice.
    Deliver(SettlementDelivery),
}

/// The delivery controller behind the plugin's event subscriptions.
///
/// Wiring contract for integration:
/// - `handle_event` consumes registry events (`owners: 'scope'`).
/// - `plan_delivery`/`take_read_then_plan` sequence each uncollected
///   settlement: check `should_hold_read`, take the consuming read when told
///   to, then call `plan_delivery` with the owner status fact.
/// - `on_inbox_claimed` resets the wake budget on user-authored input.
/// - `on_user_message_logged` drops notices the session log committed.
/// - `begin_released_read`/`end_released_read` bracket a `job_output` wait
///   released by user input, and `end_released_read` returns a suppressed
///   settlement that must be delivered when the read never committed.
#[derive(Debug)]
pub struct ToolJobsController {
    config: ResolvedConfig,
    /// Each completion notice until the model receives its output.
    pending: HashMap<String, PendingNotice>,
    /// Live jobs whose kill the model itself requested through `job_kill`.
    killed_by_model: HashSet<String>,
    /// Waits this plugin ended on next-step input whose consuming read has
    /// not committed yet, as a pending claim count per job.
    released_reads: HashMap<String, usize>,
    /// A settlement a released read is expected to carry; delivered at once
    /// if that read never commits.
    suppressed_settlements: HashMap<String, SettledEvent>,
    /// Turns this plugin opened on each agent since that agent last consumed
    /// human input.
    spent_wakes: HashMap<AgentToken, usize>,
}

impl ToolJobsController {
    /// Create the controller for one resolved, validated configuration.
    pub fn new(config: ResolvedConfig) -> Self {
        Self {
            config,
            pending: HashMap::new(),
            killed_by_model: HashSet::new(),
            released_reads: HashMap::new(),
            suppressed_settlements: HashMap::new(),
            spent_wakes: HashMap::new(),
        }
    }

    /// The notices currently pending, for inspection and testing.
    pub fn pending(&self) -> &HashMap<String, PendingNotice> {
        &self.pending
    }

    /// Whether the settlement's consuming read should be taken at settlement
    /// time: a stream longer than the bound cannot fit, so the read stays in
    /// the registry.
    pub fn should_hold_read(&self, event: &SettledEvent) -> bool {
        let inline_bytes = self.config.inline_output_bytes;
        inline_bytes > 0.0 && event.job.output.total as f64 <= inline_bytes
    }

    /// Registry event intake, mirroring the `ctx.jobs.events.subscribe`
    /// listener: returns the settlement to deliver when this event is one no
    /// caller collected, or `None` when the event is removal cleanup, an
    /// already-delivered settlement, or one suppressed for a released read.
    pub fn handle_event(&mut self, event: &ToolJobsEvent) -> Option<SettledEvent> {
        match event {
            ToolJobsEvent::Removed { job } => {
                self.killed_by_model.remove(&job.id);
                self.pending.remove(&job.id);
                None
            }
            ToolJobsEvent::Settled(settled) => {
                // The model's own kill result and a live waiter's collection both
                // deliver this settlement; only a settlement no caller collected is
                // held for a released read that has not committed yet.
                if self.killed_by_model.remove(&settled.job.id) || settled.awaited {
                    return None;
                }
                if self.released_reads.contains_key(&settled.job.id) {
                    self.suppressed_settlements
                        .insert(settled.job.id.clone(), settled.clone());
                    return None;
                }
                Some(settled.clone())
            }
            ToolJobsEvent::Other => None,
        }
    }

    /// Plan the delivery of one settlement no caller collected.
    ///
    /// Facts the integration layer supplies:
    /// - `owner_idle`: `Some(true)` when the owner's agent exists and is idle,
    ///   `Some(false)` when busy, `None` when no agent is registered (no inbox
    ///   is left).
    /// - `held`: the consuming read text when `should_hold_read` directed the
    ///   read; `None` otherwise.
    ///
    /// A successful plan also records the pending notice; `message_id` is the
    /// id integration assigned the created user message. `agent` is the exact
    /// agent instance token the wake budget is keyed by.
    pub fn plan_delivery(
        &mut self,
        event: &SettledEvent,
        agent: AgentToken,
        owner_idle: Option<bool>,
        held: Option<String>,
        message_id: &str,
    ) -> SettlementPlan {
        if event.cause == JobSettleCause::Teardown || event.job.owner.is_none() {
            return SettlementPlan::Drop;
        }
        let owner = event.job.owner.clone().unwrap();
        if owner_idle.is_none() {
            return SettlementPlan::Drop;
        }
        let idle = owner_idle.unwrap();
        let inline = held.as_deref().and_then(|text| {
            inline_completion_notice(&event.job, text, self.config.inline_output_bytes as usize)
        });
        let text = match &inline {
            Some(inline) => inline.clone(),
            None => fit_completion_notice(&event.job),
        };
        self.pending.insert(
            event.job.id.clone(),
            PendingNotice {
                owner: owner.clone(),
                message_id: message_id.to_string(),
                inline: inline.is_some(),
                held,
            },
        );
        let mut kind = DeliveryKind::Inject;
        if self.config.completion_delivery == CompletionDelivery::Wakeup && idle {
            match self.config.max_consecutive_wakes {
                None => kind = DeliveryKind::Followup,
                Some(budget) => {
                    let spent = self.spent_wakes.get(&agent).copied().unwrap_or(0);
                    if (spent as f64) < budget {
                        self.spent_wakes.insert(agent, spent + 1);
                        kind = DeliveryKind::Followup;
                    }
                }
            }
        }
        SettlementPlan::Deliver(SettlementDelivery {
            owner,
            job_id: event.job.id.clone(),
            text,
            summary: completion_summary(&event.job),
            kind,
        })
    }

    /// `agent/inbox/claimed`: claiming is the point the human's input actually
    /// enters a step; a notice this plugin itself queued must not refill the
    /// budget it just spent. `source_is_user` is the message source check.
    pub fn on_inbox_claimed(&mut self, agent: AgentToken, source_is_user: bool) {
        if self.config.completion_delivery == CompletionDelivery::Wakeup
            && self.config.max_consecutive_wakes.is_some()
            && source_is_user
        {
            self.spent_wakes.remove(&agent);
        }
    }

    /// `session/event` of type `user/message` with source kind `tool-jobs`:
    /// a logged notice keeps only a read it did not carry, for `job_output`.
    pub fn on_user_message_logged(&mut self, session_id: &str, message_id: &str) {
        let ids: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, notice)| notice.message_id == message_id && notice.owner == session_id)
            .filter(|(_, notice)| notice.inline || notice.held.is_none())
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.pending.remove(&id);
        }
    }

    /// Record a kill the model itself requested through `job_kill`: that tool
    /// result is the model's delivery, so the settlement notice would only
    /// repeat it. Called only when the kill outcome is `requested`.
    pub fn record_model_kill(&mut self, job_id: &str) {
        self.killed_by_model.insert(job_id.to_string());
    }

    /// Begin one released-read claim for a wait user input ended; parallel
    /// waits on the same job stack until the last of their reads commits.
    pub fn begin_released_read(&mut self, job_id: &str) {
        *self.released_reads.entry(job_id.to_string()).or_insert(0) += 1;
    }

    /// Whether a released-read claim is open for this job.
    pub fn has_released_read(&self, job_id: &str) -> bool {
        self.released_reads.contains_key(job_id)
    }

    /// End one released-read claim. When every released read committed, the
    /// result carried the settlement; when a suppressed settlement exists and
    /// the last claim closes without a committing read, it is returned so the
    /// integration layer delivers it at once. The committing-read path calls
    /// `commit_released_read` instead.
    pub fn end_released_read(&mut self, job_id: &str) -> Option<SettledEvent> {
        let pending = self.released_reads.get_mut(job_id)?;
        *pending -= 1;
        if *pending != 0 {
            return None;
        }
        self.released_reads.remove(job_id);
        self.suppressed_settlements.remove(job_id)
    }

    /// The committing read carries any settlement the released wait
    /// suppressed (`job_output`'s read path).
    pub fn commit_released_read(&mut self, job_id: &str) {
        self.suppressed_settlements.remove(job_id);
    }

    /// `job_output` withdraws a notice still pending, which would only repeat
    /// its result: returns the notice so integration removes the message from
    /// the owner's inbox, and the caller prepends `held` to its result text.
    pub fn withdraw_notice(&mut self, job_id: &str) -> Option<PendingNotice> {
        self.pending.remove(job_id)
    }

    /// Inspect a pending notice without withdrawing it.
    pub fn pending_notice(&self, job_id: &str) -> Option<&PendingNotice> {
        self.pending.get(job_id)
    }

    /// Test hook inserting a suppressed settlement directly.
    #[cfg(test)]
    pub fn suppressed_settlements_insert_for_test(&mut self, job_id: &str, event: SettledEvent) {
        self.suppressed_settlements
            .insert(job_id.to_string(), event);
    }
}
