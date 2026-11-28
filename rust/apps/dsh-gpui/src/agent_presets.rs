//! GPUI mounting of the oracle agent-preset seat and settings surfaces.

use std::cell::RefCell;
use std::rc::Rc;

use async_trait::async_trait;
use dsh_ui_prelude::futures::FutureExt;
use dsh_ui_prelude::gpui::{App, Context, Entity, Render, Window, div, prelude::*};
use serde_json::{Value, json};

pub use dsh_client_ui_agent_preset::units::u154b;
pub use dsh_client_ui_agent_preset::units::{u154a, u154b as exported_u154b};

use crate::{HostBridge, RpcFailure, host_rpc_full};

fn remote_error(error: RpcFailure) -> u154b::RemoteError {
    u154b::RemoteError {
        code: error.code,
        message: error.message,
        details: error.details,
    }
}

#[derive(Clone)]
pub struct HostAgentPresetsRemote {
    bridge: HostBridge,
}

impl HostAgentPresetsRemote {
    pub fn new(bridge: HostBridge) -> Self {
        Self { bridge }
    }

    async fn call(&self, method: &'static str, args: Value) -> Result<Value, u154b::RemoteError> {
        let Some(backend) = self.bridge.backend.clone() else {
            return Err(u154b::RemoteError::new(
                "gateway/internal",
                "desktop backend is unavailable",
            ));
        };
        host_rpc_full(&backend, method, args)
            .await
            .map_err(remote_error)
    }
}

#[async_trait(?Send)]
impl u154b::remote::AgentPresetsRemote for HostAgentPresetsRemote {
    async fn list(&self) -> u154b::types::RemoteResult<u154b::AgentPresetRoster> {
        serde_json::from_value(self.call("agentPresets/list", json!({})).await?)
            .map_err(|error| u154b::RemoteError::new("gateway/result-invalid", error.to_string()))
    }

    async fn read(&self, id: &str) -> u154b::types::RemoteResult<u154b::AgentPresetDocument> {
        serde_json::from_value(
            self.call("agentPresets/read", json!({ "agentPreset": id }))
                .await?,
        )
        .map_err(|error| u154b::RemoteError::new("gateway/result-invalid", error.to_string()))
    }

    async fn select(
        &self,
        session_id: &u154b::SessionId,
        agent_preset: &str,
    ) -> u154b::types::RemoteResult<String> {
        serde_json::from_value(
            self.call(
                "agentPresets/select",
                json!({ "agent": session_id.as_str(), "agentPreset": agent_preset }),
            )
            .await?,
        )
        .map_err(|error| u154b::RemoteError::new("gateway/result-invalid", error.to_string()))
    }
}

#[derive(Clone)]
pub struct HostSettingsRemote {
    bridge: HostBridge,
}

impl HostSettingsRemote {
    pub fn new(bridge: HostBridge) -> Self {
        Self { bridge }
    }
}

#[async_trait(?Send)]
impl u154b::remote::SettingsRemote for HostSettingsRemote {
    async fn update(
        &self,
        namespace: &str,
        patch: Value,
        expected_revision: Option<u64>,
    ) -> u154b::types::RemoteResult<Value> {
        let Some(backend) = self.bridge.backend.clone() else {
            return Err(u154b::RemoteError::new(
                "gateway/internal",
                "desktop backend is unavailable",
            ));
        };
        let mut args = json!({ "ns": namespace, "patch": patch });
        if let Some(revision) = expected_revision {
            args["expectedRevision"] = json!(revision);
        }
        host_rpc_full(&backend, "settings/update", args)
            .await
            .map_err(remote_error)
    }
}

fn row_out(row: &u154b::AgentPresetRow) -> u154a::AgentPresetRow {
    u154a::AgentPresetRow {
        id: row.id.clone(),
        is_default: row.is_default,
        name: row.name.clone(),
        description: row.description.clone(),
        broken: row.broken.clone(),
    }
}

fn option_out(option: &u154b::AgentPresetOption) -> u154a::AgentPresetOption {
    u154a::AgentPresetOption {
        id: option.id.clone(),
        name: option.name.clone(),
        description: option.description.clone(),
    }
}

fn section_state_out(state: &u154b::AgentPresetSectionState) -> u154a::AgentPresetSectionState {
    u154a::AgentPresetSectionState {
        status: match state.status {
            u154b::section_store::SectionStatus::Idle => u154a::RosterStatus::Idle,
            u154b::section_store::SectionStatus::Loading => u154a::RosterStatus::Loading,
            u154b::section_store::SectionStatus::Ready => u154a::RosterStatus::Ready,
            u154b::section_store::SectionStatus::Error => u154a::RosterStatus::Error,
        },
        error: state.error.clone(),
        saving: state.saving,
        rows: state.rows.iter().map(row_out).collect(),
        view: state.view.as_ref().map(|view| u154a::PresetView {
            id: view.id.clone(),
            title: view.title.clone(),
            content: view.content.clone(),
        }),
    }
}

fn seat_state_out(state: &u154b::AgentPresetSeatState) -> u154a::AgentPresetSeatState {
    u154a::AgentPresetSeatState {
        options: state.options.iter().map(option_out).collect(),
        current: state.current.clone(),
        error: state.error.as_ref().map(|error| match error {
            u154b::seat_store::SeatError::Message(message) => {
                u154a::SeatError::Message(message.clone())
            }
            u154b::seat_store::SeatError::Refusal(refusal) => u154a::SeatError::Refused {
                preset: option_out(&refusal.preset),
                reason: refusal.reason.clone(),
            },
        }),
        busy: state.busy,
        introduce: state.introduce,
    }
}

fn spawn(cx: &mut App, task: impl std::future::Future<Output = ()> + 'static) {
    cx.spawn(async move |_| task.await).detach();
}

pub struct AgentPresetSectionSurface {
    controller: u154b::AgentPresetSectionController,
    developer_tools: u154b::SnapshotStore<bool>,
    view: Entity<u154a::AgentPresetSectionView>,
    _observation: u154b::gpui_bind::StoreObservation,
}

impl AgentPresetSectionSurface {
    pub fn new(
        copy: u154a::AgentPresetCopy,
        controller: u154b::AgentPresetSectionController,
        seat: u154b::AgentPresetSeatController,
        developer_tools: u154b::SnapshotStore<bool>,
        start_creator_draft: Option<u154a::Action>,
        close_settings: u154a::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let load = controller.clone();
        let view_action = controller.clone();
        let close_view = controller.clone();
        let make_default = controller.clone();
        let actions = u154a::SectionActions {
            load: Rc::new(move |_, cx| {
                let load = load.clone();
                spawn(cx, async move { load.load().await });
            }),
            view: Rc::new(move |id, _, cx| {
                let view_action = view_action.clone();
                let id = id.to_owned();
                spawn(cx, async move { view_action.view(&id).await });
            }),
            close_view: Rc::new(move |_, _| close_view.close_view()),
            make_default: Rc::new(move |id, _, cx| {
                let make_default = make_default.clone();
                let seat = seat.clone();
                let id = id.to_owned();
                let sync = seat.blank_session_id().map(|expected| {
                    Rc::new(move |selected: String| {
                        let seat = seat.clone();
                        let expected = expected.clone();
                        async move { seat.sync_blank_session(&expected, &selected).await }
                            .boxed_local()
                    }) as u154b::section_store::BlankSessionSync
                });
                spawn(
                    cx,
                    async move { make_default.make_default(&id, sync).await },
                );
            }),
            start_creator_draft,
            close_settings,
        };
        let view = cx.new(|cx| u154a::AgentPresetSectionView::new(copy, actions, window, cx));
        let observation = u154b::gpui_bind::observe_store(controller.store(), cx);
        Self {
            controller,
            developer_tools,
            view,
            _observation: observation,
        }
    }
}

impl Render for AgentPresetSectionSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = section_state_out(&self.controller.store().snapshot());
        let developer_tools = *self.developer_tools.snapshot();
        self.view.update(cx, |view, cx| {
            view.update(state, developer_tools, window, cx);
        });
        div().size_full().child(self.view.clone())
    }
}

pub struct AgentPresetSeatSurface {
    controller: u154b::AgentPresetSeatController,
    developer_tools: u154b::SnapshotStore<bool>,
    view: Entity<u154a::AgentPresetSeatView>,
    _observation: u154b::gpui_bind::StoreObservation,
}

impl AgentPresetSeatSurface {
    pub fn new(
        copy: u154a::AgentPresetCopy,
        controller: u154b::AgentPresetSeatController,
        developer_tools: u154b::SnapshotStore<bool>,
        analytics: Rc<dyn Fn(String, String, bool)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let load = controller.clone();
        let select = controller.clone();
        let dismiss = controller.clone();
        let introduced = controller.clone();
        let actions = u154a::SeatActions {
            load: Rc::new(move |_, cx| {
                let load = load.clone();
                spawn(cx, async move { load.load().await });
            }),
            select: Rc::new(move |id, _, cx| {
                let select = select.clone();
                let analytics = analytics.clone();
                let id = id.to_owned();
                spawn(cx, async move {
                    let from = select.store().snapshot().current.clone();
                    let outcome = select.select(&id).await;
                    if matches!(
                        outcome,
                        u154b::AgentPresetApplyOutcome::Applied
                            | u154b::AgentPresetApplyOutcome::Staged
                    ) {
                        analytics(from, id, true);
                    }
                });
            }),
            dismiss_refusal: Rc::new(move |_, _, _| {
                if let Some(error) = dismiss.store().snapshot().error.clone() {
                    dismiss.dismiss_refusal(&error);
                }
            }),
            introduced: Rc::new(move |_, _| introduced.introduced()),
        };
        let view = cx.new(|cx| u154a::AgentPresetSeatView::new(copy, actions, window, cx));
        let observation = u154b::gpui_bind::observe_store(controller.store(), cx);
        Self {
            controller,
            developer_tools,
            view,
            _observation: observation,
        }
    }

    pub fn controller(&self) -> &u154b::AgentPresetSeatController {
        &self.controller
    }
}

impl Render for AgentPresetSeatSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = seat_state_out(&self.controller.store().snapshot());
        let developer_tools = *self.developer_tools.snapshot();
        self.view.update(cx, |view, cx| {
            view.update(state, developer_tools, window, cx);
        });
        div().child(self.view.clone())
    }
}

pub struct AgentPresetSurfaces {
    pub section: Entity<AgentPresetSectionSurface>,
    pub seat: Entity<AgentPresetSeatSurface>,
    pub section_controller: u154b::AgentPresetSectionController,
    pub seat_controller: u154b::AgentPresetSeatController,
    pub coding_tools: u154b::SnapshotStore<Option<bool>>,
    pub developer_tools: u154b::SnapshotStore<bool>,
    pub preset_form: Rc<u154b::SnapshotStore<u154b::PresetFormSnapshot>>,
    pub current_session: Rc<RefCell<Option<u154b::seat_store::SeatSession>>>,
    pub remote: Rc<HostAgentPresetsRemote>,
}

impl AgentPresetSurfaces {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        bridge: HostBridge,
        locale: dsh_ui_prelude::Locale,
        start_creator_draft: Option<u154a::Action>,
        close_settings: u154a::Action,
        window: &mut Window,
        cx: &mut Context<crate::HarnessShell>,
    ) -> Self {
        let remote = Rc::new(HostAgentPresetsRemote::new(bridge.clone()));
        let settings = Rc::new(HostSettingsRemote::new(bridge.clone()));
        let coding_tools = u154b::SnapshotStore::new(None::<bool>);
        let developer_tools = u154b::SnapshotStore::new(true);
        let preset_form = Rc::new(u154b::SnapshotStore::new(u154b::PresetFormSnapshot {
            status: u154b::ConfigFormStatus::Loading,
            writable: false,
            revision: None,
        }));
        let copy = Rc::new(u154b::locale::AgentPresetCopy { locale });
        let section_controller = u154b::AgentPresetSectionController::new(
            remote.clone(),
            settings,
            preset_form.clone(),
            copy,
        );
        let current_session = Rc::new(RefCell::new(None));
        let staged = Rc::new(RefCell::new(u154b::seat_store::AgentPresetStage::default()));
        let reader = {
            let current_session = current_session.clone();
            Rc::new(move || current_session.borrow().clone())
        };
        let seat_controller = u154b::AgentPresetSeatController::new(remote.clone(), reader, staged);
        let analytics_bridge = bridge;
        let analytics = Rc::new(move |from: String, to: String, enabled: bool| {
            let Some(backend) = analytics_bridge.backend.clone() else {
                return;
            };
            let event = json!({
                "eventName": "agent_preset_switch",
                "attributes": {
                    "switch_from": u154b::analytics::analytics_mode(&from).map_or("other", |m| m.as_str()),
                    "switch_to": u154b::analytics::analytics_mode(&to).map_or("other", |m| m.as_str()),
                    "code_work_view_enabled": enabled,
                },
                "timestamp": chrono::Utc::now().timestamp_millis(),
            });
            analytics_bridge.runtime.spawn(async move {
                let _ = host_rpc_full(
                    &backend,
                    "productAnalytics/report",
                    json!({ "event": event }),
                )
                .await;
            });
        });
        let section = cx.new(|cx| {
            AgentPresetSectionSurface::new(
                u154a::AgentPresetCopy::new(locale),
                section_controller.clone(),
                seat_controller.clone(),
                developer_tools.clone(),
                start_creator_draft,
                close_settings,
                window,
                cx,
            )
        });
        let seat = cx.new(|cx| {
            AgentPresetSeatSurface::new(
                u154a::AgentPresetCopy::new(locale),
                seat_controller.clone(),
                developer_tools.clone(),
                analytics,
                window,
                cx,
            )
        });
        Self {
            section,
            seat,
            section_controller,
            seat_controller,
            coding_tools,
            developer_tools,
            preset_form,
            current_session,
            remote,
        }
    }
}
