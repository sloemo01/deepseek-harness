//! Installation-scoped desktop introduction and ordered settings effects.

use std::collections::VecDeque;

use dsh_prelude::serde::{Deserialize, Serialize};

use super::{AccountSnapshot, AccountStatus, BalanceResult};

pub const NAMESPACE: &str = "ui-settings-account";
pub const CHAT_NAMESPACE: &str = "ui-chat";
pub const DEVELOPER_TOOLS_NAMESPACE: &str = "ui-settings";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum Step {
    #[default]
    Welcome,
    Credit,
    Purpose,
    Process,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum Purpose {
    Office,
    Development,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum Process {
    Compact,
    Standard,
    Detailed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum Usage {
    #[default]
    Compact,
    Detailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum Completion {
    Completed,
    Skipped,
    ApiKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finish {
    Completed,
    Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase", default)]
pub struct Progress {
    pub version: u8,
    pub step: Step,
    pub purpose: Option<Purpose>,
    pub process: Option<Process>,
    pub completion: Option<Completion>,
    pub usage: Usage,
    pub developer_tools: bool,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            version: 1,
            step: Step::Welcome,
            purpose: None,
            process: None,
            completion: None,
            usage: Usage::Compact,
            developer_tools: false,
        }
    }
}

/// `Some(None)` clears a nullable field; `None` leaves it unchanged.
#[derive(Clone, Copy, Debug, Default)]
pub struct Change {
    pub step: Option<Step>,
    pub purpose: Option<Option<Purpose>>,
    pub process: Option<Option<Process>>,
}

impl Change {
    fn apply(self, mut progress: Progress) -> Progress {
        if let Some(step) = self.step {
            progress.step = step;
        }
        if let Some(purpose) = self.purpose {
            progress.purpose = purpose;
        }
        if let Some(process) = self.process {
            progress.process = process;
        }
        progress
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FormStatus {
    #[default]
    Loading,
    Ready,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SettingsSnapshot {
    pub status: FormStatus,
    pub writable: bool,
    pub value: Option<Progress>,
    pub chat_ready: bool,
    pub describe_failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Loading,
    Ready,
    Saving,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnboardingError {
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub status: Status,
    pub visible: bool,
    pub progress: Progress,
    pub credit_funded: bool,
    pub error: Option<OnboardingError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// The safe boolean-only metadata check used by native welcome.
    ReadApiKeyPresence,
    EnsureSettings,
    /// Apply both paths in a single revision-checked settings mutation.
    SaveChat {
        transcript_view: Option<Process>,
        performance_usage: Usage,
    },
    SetDeveloperTools(bool),
    /// Persist every field, including nulls, in one mutation.
    SaveProgress(Progress),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effect {
    pub id: EffectId,
    pub command: Command,
}

/// Mutations include both the server's acceptance and its accepted snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    ApiKeyPresence(Option<bool>),
    Settings(SettingsSnapshot),
    Chat {
        accepted: bool,
        transcript_view: Option<Process>,
        performance_usage: Usage,
    },
    DeveloperTools(bool),
    Progress {
        accepted: bool,
        saved: Option<Progress>,
    },
}

#[derive(Clone, Copy)]
struct Write {
    request: Option<Request>,
    next: Progress,
    apply_preferences: bool,
    preview: bool,
    completes: bool,
}

struct ActiveWrite {
    write: Write,
    effect: Effect,
    account: Option<AccountStatus>,
}

/// Driven from the GPUI thread. Publish the changed projection and dispatch
/// effects asynchronously; feed subsequent accepted snapshots and results here.
#[derive(Default)]
pub struct Controller {
    serial: u64,
    settings: SettingsSnapshot,
    account: Option<AccountStatus>,
    account_failed: bool,
    has_credit: bool,
    credit_funded: Option<bool>,
    key: Option<bool>,
    key_check: Option<EffectId>,
    queue: VecDeque<Write>,
    active: Option<ActiveWrite>,
    draft: Option<(Request, Progress)>,
    complete: Option<(Request, Finish)>,
    last_update: Option<bool>,
    ensure: Option<(EffectId, Request)>,
    failed: Option<Write>,
    effects: VecDeque<Effect>,
    settled: VecDeque<(Request, bool)>,
    disposed: bool,
}

impl Controller {
    pub fn settings_changed(&mut self, value: SettingsSnapshot) {
        if self.disposed {
            return;
        }
        self.settings = value;
        self.drive();
    }

    pub fn account_changed(&mut self, account: &AccountSnapshot) {
        if self.disposed {
            return;
        }
        self.account = account.status();
        self.account_failed = account.failed;
        self.has_credit = account
            .balance
            .as_ref()
            .is_some_and(BalanceResult::has_credit);
        self.drive();
    }

    pub fn state(&self) -> State {
        let progress = self
            .draft
            .map(|(_, draft)| draft)
            .or(self.settings.value)
            .unwrap_or_default();
        let unavailable = self.unavailable();
        let read_failed =
            self.settings.status == FormStatus::Loading && self.settings.describe_failed;
        let error = (unavailable || read_failed || self.failed.is_some())
            .then_some(OnboardingError::Settings);
        let status = if self.complete.is_some() || self.active.is_some() && self.draft.is_none() {
            Status::Saving
        } else if error.is_some() || self.account.is_none() && self.account_failed {
            Status::Error
        } else if self.settings.status == FormStatus::Loading || self.account.is_none() {
            Status::Loading
        } else {
            Status::Ready
        };
        State {
            status,
            progress,
            visible: progress.step != Step::Done && self.signed_in() && !unavailable,
            credit_funded: self.credit_funded.unwrap_or(false),
            error,
        }
    }

    pub fn invalidate_credentials(&mut self) {
        self.key_check = None;
        self.key = None;
        self.clear_api_key_failure();
        self.drive();
    }

    pub fn update(&mut self, change: Change) -> Option<Request> {
        if self.complete.is_some()
            || (self.active.is_some() && self.draft.is_none())
            || self.disposed
            || !self.signed_in()
        {
            return None;
        }
        let current = self.draft.map(|(_, draft)| draft).or(self.settings.value)?;
        if current.step == Step::Done {
            return None;
        }
        let request = Request(self.next_id());
        let next = change.apply(current);
        self.draft = Some((request, next));
        self.failed = None;
        self.queue.push_back(Write {
            request: Some(request),
            next,
            apply_preferences: false,
            preview: true,
            completes: false,
        });
        self.drive();
        Some(request)
    }

    pub fn complete(&mut self, reason: Finish) -> Option<Request> {
        if self.complete.is_some() || self.disposed || !self.signed_in() {
            return None;
        }
        let request = Request(self.next_id());
        self.complete = Some((request, reason));
        self.drive();
        Some(request)
    }

    pub fn retry(&mut self) -> Option<Request> {
        if self.active.is_some()
            || self.complete.is_some()
            || self.draft.is_some()
            || self.disposed
            || !self.signed_in()
        {
            return None;
        }
        if self.settings.status == FormStatus::Loading && self.settings.describe_failed {
            let request = Request(self.next_id());
            let effect = self.effect(Command::EnsureSettings);
            self.ensure = Some((effect.id, request));
            return Some(request);
        }
        let pending = self.failed?;
        let request = Request(self.next_id());
        self.start(Write {
            request: Some(request),
            preview: false,
            completes: false,
            ..pending
        });
        Some(request)
    }

    pub fn next_effect(&mut self) -> Option<Effect> {
        while let Some(effect) = self.effects.pop_front() {
            if effect.command == Command::ReadApiKeyPresence && self.key_check != Some(effect.id) {
                continue;
            }
            if self.active.as_ref().is_some_and(|active| {
                active.effect.id == effect.id && active.account != self.account
            }) {
                if let Some(active) = self.active.take() {
                    self.settle(active.write, false);
                }
                self.drive();
                continue;
            }
            return Some(effect);
        }
        None
    }

    pub fn next_settlement(&mut self) -> Option<(Request, bool)> {
        self.settled.pop_front()
    }

    pub fn resolve(&mut self, id: EffectId, outcome: Outcome) {
        if self.disposed {
            return;
        }
        if self.key_check == Some(id) {
            let Outcome::ApiKeyPresence(present) = outcome else {
                return;
            };
            self.key_check = None;
            self.key = Some(present.unwrap_or(false));
        } else if let Some((matching, request)) =
            self.ensure.filter(|&(matching, _)| matching == id)
        {
            let Outcome::Settings(value) = outcome else {
                return;
            };
            debug_assert_eq!(matching, id);
            self.ensure = None;
            self.settings = value;
            self.settled
                .push_back((request, value.status == FormStatus::Ready));
        } else if self
            .active
            .as_ref()
            .is_some_and(|active| active.effect.id == id)
        {
            self.resolve_write(outcome);
        }
        self.drive();
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
        self.effects.clear();
        self.key_check = None;
        if let Some(active) = self.active.take() {
            self.settle(active.write, false);
        }
        while let Some(write) = self.queue.pop_front() {
            self.settle(write, false);
        }
        if let Some((request, _)) = self.complete.take() {
            self.settled.push_back((request, false));
        }
        if let Some((_, request)) = self.ensure.take() {
            self.settled.push_back((request, false));
        }
    }

    fn signed_in(&self) -> bool {
        self.account == Some(AccountStatus::CredentialStored)
    }

    fn unavailable(&self) -> bool {
        self.settings.status == FormStatus::Unavailable
            || self.settings.status == FormStatus::Ready && !self.settings.writable
    }

    fn next_id(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    fn effect(&mut self, command: Command) -> Effect {
        let effect = Effect {
            id: EffectId(self.next_id()),
            command,
        };
        self.effects.push_back(effect);
        effect
    }

    fn clear_api_key_failure(&mut self) {
        if self
            .failed
            .is_some_and(|write| write.next.completion == Some(Completion::ApiKey))
        {
            self.failed = None;
        }
    }

    fn drive(&mut self) {
        if self.disposed {
            return;
        }
        if !self.signed_in() {
            self.credit_funded = None;
        } else {
            self.clear_api_key_failure();
            if self.credit_funded.is_none()
                && self.settings.status == FormStatus::Ready
                && self.state().progress.step == Step::Credit
            {
                self.credit_funded = Some(self.has_credit);
            }
        }
        if self.active.is_some() {
            return;
        }
        while let Some(write) = self.queue.pop_front() {
            if self.signed_in() {
                self.start(write);
                return;
            }
            self.settle(write, false);
        }
        if let Some((request, reason)) = self.complete {
            if let Some(next) = self.finish_progress(reason) {
                self.start(Write {
                    request: Some(request),
                    next,
                    apply_preferences: true,
                    preview: false,
                    completes: true,
                });
                return;
            }
            self.complete = None;
            self.settled.push_back((request, false));
        }
        let progress = self.state().progress;
        if progress.step == Step::Done
            || self.unavailable()
            || self.settings.status != FormStatus::Ready
            || !self.settings.chat_ready
            || self.account != Some(AccountStatus::SignedOut)
        {
            return;
        }
        match self.key {
            Some(true) if self.failed.is_none() => self.start(Write {
                request: None,
                next: Progress {
                    step: Step::Done,
                    process: Some(Process::Standard),
                    usage: Usage::Detailed,
                    developer_tools: true,
                    completion: Some(Completion::ApiKey),
                    ..progress
                },
                apply_preferences: true,
                preview: false,
                completes: false,
            }),
            None if self.key_check.is_none() => {
                self.key_check = Some(self.effect(Command::ReadApiKeyPresence).id);
            }
            _ => {}
        }
    }

    fn finish_progress(&self, reason: Finish) -> Option<Progress> {
        if self.last_update == Some(false) || !self.signed_in() {
            return None;
        }
        let current = self.settings.value?;
        if matches!(current.step, Step::Welcome | Step::Done) {
            return None;
        }
        let office = reason == Finish::Completed && current.purpose == Some(Purpose::Office);
        let development = reason == Finish::Completed && !office;
        let (process, completion) = match reason {
            Finish::Skipped => (Process::Standard, Completion::Skipped),
            Finish::Completed if office => (Process::Compact, Completion::Completed),
            Finish::Completed => (current.process?, Completion::Completed),
        };
        Some(Progress {
            step: Step::Done,
            process: Some(process),
            completion: Some(completion),
            usage: if development {
                Usage::Detailed
            } else {
                Usage::Compact
            },
            developer_tools: development,
            ..current
        })
    }

    fn start(&mut self, write: Write) {
        self.failed = None;
        let command = if write.apply_preferences {
            Command::SaveChat {
                transcript_view: write.next.process,
                performance_usage: write.next.usage,
            }
        } else {
            Command::SaveProgress(write.next)
        };
        let effect = self.effect(command);
        self.active = Some(ActiveWrite {
            write,
            effect,
            account: self.account,
        });
    }

    fn resolve_write(&mut self, outcome: Outcome) {
        let Some(mut active) = self.active.take() else {
            return;
        };
        let write = active.write;
        let same_account = self.account == active.account;
        let next = match (active.effect.command, outcome) {
            (
                Command::SaveChat {
                    transcript_view,
                    performance_usage,
                },
                Outcome::Chat {
                    accepted,
                    transcript_view: saved_view,
                    performance_usage: saved_usage,
                },
            ) => {
                if !accepted || saved_view != transcript_view || saved_usage != performance_usage {
                    self.fail(write);
                    return;
                }
                same_account.then_some(Command::SetDeveloperTools(write.next.developer_tools))
            }
            (Command::SetDeveloperTools(_), Outcome::DeveloperTools(accepted)) => {
                if !accepted {
                    self.fail(write);
                    return;
                }
                same_account.then_some(Command::SaveProgress(write.next))
            }
            (Command::SaveProgress(_), Outcome::Progress { accepted, saved }) => {
                self.settings.value = saved;
                if accepted && saved == Some(write.next) {
                    self.settle(write, true);
                } else {
                    self.fail(write);
                }
                return;
            }
            _ => {
                self.active = Some(active);
                return;
            }
        };
        if let Some(command) = next {
            active.effect = self.effect(command);
            self.active = Some(active);
        } else {
            self.settle(write, false);
        }
    }

    fn fail(&mut self, write: Write) {
        self.failed = Some(write);
        self.settle(write, false);
    }

    fn settle(&mut self, write: Write, result: bool) {
        if write.preview || !write.completes && write.request.is_some() {
            self.last_update = Some(result);
        }
        if write.request.is_some() && self.draft.map(|(request, _)| request) == write.request {
            self.draft = None;
        }
        if write.completes {
            self.complete = None;
        }
        if let Some(request) = write.request {
            self.settled.push_back((request, result));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{AccountLinks, AccountView};
    use super::*;

    fn controller(step: Step) -> Controller {
        let mut controller = Controller::default();
        controller.settings_changed(SettingsSnapshot {
            status: FormStatus::Ready,
            writable: true,
            value: Some(Progress {
                step,
                ..Progress::default()
            }),
            chat_ready: true,
            describe_failed: false,
        });
        controller.account_changed(&AccountSnapshot {
            view: Some(AccountView {
                status: AccountStatus::CredentialStored,
                links: AccountLinks {
                    usage_url: String::new(),
                    top_up_url: String::new(),
                },
                attempt: None,
            }),
            ..Default::default()
        });
        controller
    }

    #[test]
    fn saves_the_latest_preview_in_order_and_reverts_on_last_refusal() {
        let mut c = controller(Step::Welcome);
        let first = c
            .update(Change {
                step: Some(Step::Credit),
                ..Default::default()
            })
            .unwrap();
        let second = c
            .update(Change {
                step: Some(Step::Purpose),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(c.state().progress.step, Step::Purpose);
        let a = c.next_effect().unwrap();
        assert!(c.next_effect().is_none());
        let Command::SaveProgress(first_saved) = a.command else {
            panic!("progress");
        };
        c.resolve(
            a.id,
            Outcome::Progress {
                accepted: true,
                saved: Some(first_saved),
            },
        );
        assert_eq!(c.next_settlement(), Some((first, true)));
        let b = c.next_effect().unwrap();
        c.resolve(
            b.id,
            Outcome::Progress {
                accepted: false,
                saved: Some(first_saved),
            },
        );
        assert_eq!(c.next_settlement(), Some((second, false)));
        assert_eq!(c.state().progress.step, Step::Credit);
        assert_eq!(c.state().error, Some(OnboardingError::Settings));
        assert!(c.retry().is_some());
        assert_eq!(c.next_effect().unwrap().command, b.command);
    }

    #[test]
    fn writes_completion_only_after_confirmed_chat_and_tools() {
        let mut c = controller(Step::Credit);
        let done = c.complete(Finish::Skipped).unwrap();
        let chat = c.next_effect().unwrap();
        assert_eq!(
            chat.command,
            Command::SaveChat {
                transcript_view: Some(Process::Standard),
                performance_usage: Usage::Compact
            }
        );
        c.resolve(
            chat.id,
            Outcome::Chat {
                accepted: true,
                transcript_view: Some(Process::Standard),
                performance_usage: Usage::Compact,
            },
        );
        let tools = c.next_effect().unwrap();
        assert_eq!(tools.command, Command::SetDeveloperTools(false));
        c.resolve(tools.id, Outcome::DeveloperTools(true));
        let progress = c.next_effect().unwrap();
        let Command::SaveProgress(saved) = progress.command else {
            panic!("progress");
        };
        c.resolve(
            progress.id,
            Outcome::Progress {
                accepted: true,
                saved: Some(saved),
            },
        );
        assert_eq!(c.state().progress.completion, Some(Completion::Skipped));
        assert_eq!(c.next_settlement(), Some((done, true)));
        assert!(!c.state().visible);
    }
}
