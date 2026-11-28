//! Browser plugin mounting contract (`mount.ts` / `client/index.ts`).
//!
//! The Rust slot and remote services are owned by other migration lanes, so
//! this module defines narrow facades with the exact registration names,
//! ordering, per-Session store ownership, and Session-targeted confirmation
//! behavior of the TypeScript plugin. `AgentTeamBridge` is real bridging code:
//! it implements `selectTeamMode`, `requestDisableConfirmation`,
//! `cancelDisable`, and `disableTeam` over those facades.

use std::rc::Rc;

use dsh_ui_prelude::gpui::Task;

use super::copy::{LOCALE_NAMESPACE, TeamKey};
use super::store::{
    Subscription, TeamBoardStore, TeamDisableRequestStore, create_disable_request_store,
};
use super::types::{SessionId, TeamDisableRequest};
use super::views::{SessionAction, TeamDisableActions, TeamModePaneActions};

/// Required browser services (`export const inject = ['slots', 'locale']`).
pub const INJECT: [&str; 2] = ["slots", "locale"];

/// Slot and registration metadata exactly as mounted by `mount.ts`.
pub mod slots {
    /// Historical `/team` command rows.
    pub const COMMAND_VIEW: &str = "conversation.chat.commandview";
    pub const COMMAND_KEY: &str = "team";
    /// Shell overlay that outlives the model menu.
    pub const SHELL_OVERLAY: &str = "shell.overlay";
    pub const DISABLE_ID: &str = "agent-team.disable";
    /// Model-menu summary row.
    pub const MODEL_OPTIONS: &str = "conversation.input.model.options";
    pub const MODE_ID: &str = "agent-team";
    /// Model-menu Team pane.
    pub const MODEL_PANE: &str = "conversation.input.model.pane";
    pub const MODE_PANE_KEY: &str = "agent-team";
    /// Shared-task section body.
    pub const SESSION_PANEL_SECTION: &str = "conversation.session.panel.section";
    pub const BOARD_ID: &str = "shared-tasks";
    /// After subagents (200), before background jobs (300).
    pub const BOARD_ORDER: i32 = 250;
    /// Progress beside the section title.
    pub const SECTION_ACTIONS: &str = "conversation.session.panel.section.actions";
    pub const PROGRESS_KEY: &str = "shared-tasks";
    /// Factories consumed by the board.
    pub const PANEL_DETAILS_FACTORY: &str = "conversation.session.panel.details";
    pub const PANEL_FOLD_FACTORY: &str = "conversation.session.panel.fold";
}

/// `ctx.locale.register(NS, { zh, en, ja, es, fr, de, ru, pt })`.
pub trait LocaleRegistry {
    /// Register `(language, key, message)` rows under `namespace`.
    fn register(
        &self,
        namespace: &'static str,
        messages: Vec<(&'static str, &'static str, &'static str)>,
    ) -> Subscription;
}

/// `remote.agentTeams`.
pub trait AgentTeamsRemote {
    /// `setEnabled(sessionId, enabled)`: `Ok(None)` for an accepted response,
    /// `Ok(Some(message))` for `response.ok === false`, and `Err(message)` for
    /// a rejected remote call (the view displays either failure string alike).
    fn set_enabled(
        &self,
        session_id: SessionId,
        enabled: bool,
    ) -> Task<Result<Option<String>, String>>;
}

/// Session-bound operations created once beside the shell overlay.
pub struct AgentTeamBridge {
    remote: Rc<dyn AgentTeamsRemote>,
    disable_request: TeamDisableRequestStore,
}

impl AgentTeamBridge {
    pub fn new(remote: Rc<dyn AgentTeamsRemote>) -> Self {
        Self {
            remote,
            disable_request: create_disable_request_store(),
        }
    }

    /// The observable injected as `hooks.disableRequest`.
    pub fn disable_request_store(&self) -> TeamDisableRequestStore {
        self.disable_request.clone()
    }

    /// `selectTeamMode` from `mount.ts`.
    pub fn select_team_mode(
        &self,
        session_id: SessionId,
        enabled: bool,
    ) -> Task<Result<Option<String>, String>> {
        self.remote.set_enabled(session_id, enabled)
    }

    /// Injected operations of `TeamModePane` for one Session.
    pub fn mode_pane_actions(
        &self,
        session_id: SessionId,
        dismiss: super::views::Action,
        report_failure: super::views::FailureAction,
    ) -> TeamModePaneActions {
        let remote = self.remote.clone();
        let select_session = session_id.clone();
        let disable_request = self.disable_request.clone();
        TeamModePaneActions {
            select_team_mode: Rc::new(move |enabled| {
                remote.set_enabled(select_session.clone(), enabled)
            }),
            request_disable_confirmation: Rc::new(move |_, _| {
                disable_request.set(Some(TeamDisableRequest {
                    session_id: session_id.clone(),
                }));
            }),
            dismiss,
            report_failure,
        }
    }

    /// Injected operations of `TeamDisableConfirmation`.
    pub fn disable_actions(&self) -> TeamDisableActions {
        let request_store = self.disable_request.clone();
        let cancel_disable: SessionAction = Rc::new(move |session_id, _, _| {
            let current = request_store.snapshot();
            if current
                .as_ref()
                .as_ref()
                .is_some_and(|request| request.session_id == session_id)
            {
                request_store.set(None);
            }
        });
        let remote = self.remote.clone();
        TeamDisableActions {
            cancel_disable,
            disable_team: Rc::new(move |session_id| remote.set_enabled(session_id, false)),
        }
    }

    /// The dispose-time reset (`yield () => { disableRequest.set(null) }`).
    pub fn reset_disable_request(&self) {
        self.disable_request.set(None);
    }
}

/// What one slot registration renders; the shell maps each variant to the
/// native view in `views.rs`.
#[derive(Clone)]
pub enum AgentTeamSurface {
    /// `TeamCommandRow` keyed by the durable command id.
    CommandRow,
    /// Shell overlay form, fed by [`AgentTeamBridge::disable_request_store`].
    DisableConfirmation,
    /// Model-menu summary row.
    ModeSummary,
    /// Model-menu settings pane; inject is Session-bound.
    ModePane,
    /// Shared task rows. The store is exclusive per Session scope.
    TeamBoard(TeamBoardStore),
    /// Progress text beside the section title.
    TeamProgress,
}

/// One `slots.register` call's portable metadata.
#[derive(Clone)]
pub struct SlotRegistration {
    pub name: &'static str,
    pub key: Option<&'static str>,
    pub id: Option<&'static str>,
    pub order: Option<i32>,
    pub locale: &'static str,
    /// Reactive section title key (`label: () => t('tasks')` on the board registration).
    pub label_key: Option<TeamKey>,
    pub surface: AgentTeamSurface,
}

/// Narrow slot-service facade (`ctx.slots` / scoped `scope.slots`).
pub trait SlotRegistry {
    /// Register now; dropping the returned disposer removes the contribution.
    fn register(&self, registration: SlotRegistration) -> Subscription;
    /// `slots.inject(name, factory)`: evaluate whenever `name` is declared.
    fn inject(&self, name: &'static str, factory: Rc<dyn Fn() -> SlotRegistration>)
    -> Subscription;
}

/// Services and bridge state passed to the plugin body.
#[derive(Clone)]
pub struct AgentTeamPluginDeps {
    pub slots: Rc<dyn SlotRegistry>,
    pub locale: Rc<dyn LocaleRegistry>,
    /// Absent when the remote Agent Teams domain is unavailable; the command
    /// row and board still register exactly as in the TypeScript plugin.
    pub agent_team_bridge: Option<Rc<AgentTeamBridge>>,
}

/// Result of `apply`: all effect disposers, in registration order.
pub struct AgentTeamPluginEffects {
    pub subscriptions: Vec<Subscription>,
    /// Disable-request store owned by the shell-overlay scope.
    pub disable_request: Option<TeamDisableRequestStore>,
}

fn registration(
    name: &'static str,
    key: Option<&'static str>,
    id: Option<&'static str>,
    order: Option<i32>,
    surface: AgentTeamSurface,
) -> SlotRegistration {
    SlotRegistration {
        name,
        key,
        id,
        order,
        locale: LOCALE_NAMESPACE,
        label_key: (id == Some(slots::BOARD_ID)).then_some(TeamKey::Tasks),
        surface,
    }
}

/// `registerAgentTeamUi`: dictionaries, command rows, optional mode/overlay
/// controls, and the Session-panel shared-task section.
pub fn register_agent_team_ui(deps: AgentTeamPluginDeps) -> AgentTeamPluginEffects {
    let mut subscriptions = Vec::new();
    subscriptions.push(
        deps.locale
            .register(LOCALE_NAMESPACE, super::copy::messages().collect()),
    );

    let slots = deps.slots.clone();
    subscriptions.push(slots.inject(
        slots::COMMAND_VIEW,
        Rc::new(|| {
            registration(
                slots::COMMAND_VIEW,
                Some(slots::COMMAND_KEY),
                None,
                None,
                AgentTeamSurface::CommandRow,
            )
        }),
    ));

    let mut disable_request = None;
    if let Some(bridge) = deps.agent_team_bridge.clone() {
        disable_request = Some(bridge.disable_request_store());
        subscriptions.push(slots.inject(
            slots::SHELL_OVERLAY,
            Rc::new(|| {
                registration(
                    slots::SHELL_OVERLAY,
                    None,
                    Some(slots::DISABLE_ID),
                    None,
                    AgentTeamSurface::DisableConfirmation,
                )
            }),
        ));
        subscriptions.push(slots.inject(
            slots::MODEL_OPTIONS,
            Rc::new(|| {
                registration(
                    slots::MODEL_OPTIONS,
                    None,
                    Some(slots::MODE_ID),
                    None,
                    AgentTeamSurface::ModeSummary,
                )
            }),
        ));
        subscriptions.push(slots.inject(
            slots::MODEL_PANE,
            Rc::new(|| {
                registration(
                    slots::MODEL_PANE,
                    Some(slots::MODE_PANE_KEY),
                    None,
                    None,
                    AgentTeamSurface::ModePane,
                )
            }),
        ));
    }

    subscriptions.push(slots.inject(
        slots::SESSION_PANEL_SECTION,
        Rc::new(|| {
            registration(
                slots::SESSION_PANEL_SECTION,
                None,
                Some(slots::BOARD_ID),
                Some(slots::BOARD_ORDER),
                AgentTeamSurface::TeamBoard(TeamBoardStore::new()),
            )
        }),
    ));
    subscriptions.push(slots.inject(
        slots::SECTION_ACTIONS,
        Rc::new(|| {
            registration(
                slots::SECTION_ACTIONS,
                Some(slots::PROGRESS_KEY),
                None,
                None,
                AgentTeamSurface::TeamProgress,
            )
        }),
    ));

    AgentTeamPluginEffects {
        subscriptions,
        disable_request,
    }
}

/// Browser plugin body (`apply(ctx)`).
pub fn apply(deps: AgentTeamPluginDeps) -> AgentTeamPluginEffects {
    register_agent_team_ui(deps)
}

/// Node half of the TypeScript package (`src/index.ts` has an intentionally empty body).
pub fn host_apply() {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct LocaleFake {
        rows: RefCell<Vec<(&'static str, &'static str, &'static str)>>,
    }

    impl LocaleRegistry for LocaleFake {
        fn register(
            &self,
            namespace: &'static str,
            messages: Vec<(&'static str, &'static str, &'static str)>,
        ) -> Subscription {
            assert_eq!(namespace, LOCALE_NAMESPACE);
            *self.rows.borrow_mut() = messages;
            Box::new(|| {})
        }
    }

    #[derive(Default)]
    struct SlotsFake {
        registrations: RefCell<Vec<SlotRegistration>>,
    }

    impl SlotRegistry for SlotsFake {
        fn register(&self, registration: SlotRegistration) -> Subscription {
            self.registrations.borrow_mut().push(registration);
            Box::new(|| {})
        }

        fn inject(
            &self,
            _name: &'static str,
            factory: Rc<dyn Fn() -> SlotRegistration>,
        ) -> Subscription {
            self.register(factory())
        }
    }

    #[test]
    fn registration_metadata_matches_mount_order_and_labels() {
        let locale = LocaleFake {
            rows: RefCell::new(Vec::new()),
        };
        let slots = Rc::new(SlotsFake::default());
        let effects = register_agent_team_ui(AgentTeamPluginDeps {
            slots: slots.clone(),
            locale: Rc::new(locale),
            agent_team_bridge: None,
        });
        assert_eq!(effects.subscriptions.len(), 4);
        assert!(effects.disable_request.is_none());
        let registrations = slots.registrations.borrow();
        let shape: Vec<_> = registrations
            .iter()
            .map(|registration| {
                (
                    registration.name,
                    registration.key,
                    registration.id,
                    registration.order,
                    registration.label_key,
                )
            })
            .collect();
        assert_eq!(
            shape,
            vec![
                (
                    slots::COMMAND_VIEW,
                    Some(slots::COMMAND_KEY),
                    None,
                    None,
                    None
                ),
                (
                    slots::SESSION_PANEL_SECTION,
                    None,
                    Some(slots::BOARD_ID),
                    Some(slots::BOARD_ORDER),
                    Some(TeamKey::Tasks),
                ),
                (
                    slots::SECTION_ACTIONS,
                    Some(slots::PROGRESS_KEY),
                    None,
                    None,
                    None,
                ),
            ]
        );
    }
}
