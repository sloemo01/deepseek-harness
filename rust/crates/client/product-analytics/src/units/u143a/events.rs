use dsh_prelude::{
    serde::{Deserialize, Serialize},
    serde_json::{self, Map, Value},
};

use super::Environment;

macro_rules! categories {
    ($($name:ident { $($variant:ident $(= $value:literal)?),+ }),+ $(,)?) => {$(
        #[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
        #[serde(crate = "dsh_prelude::serde", rename_all = "snake_case")]
        pub enum $name { $($(#[serde(rename = $value)])? $variant),+ }
    )+};
}

categories! {
    AuthButton { SignIn, ApiKey = "api-key" },
    OnboardingPage { Welcome = "onboarding_welcome", Recharge = "onboarding_recharge",
        UseCase = "onboarding_use_case", Process = "onboarding_process" },
    OnboardingButton { Next, Back, Skip, Charge, Later, Continue },
    SelectedContent { Office, Code, CodeOffice, FocusResult, KeyDetail, FullProcess },
    Popup { SkipCharge, SkipSetting },
    PopupButton { Charge, Know, Enter, Setting, Close },
    RunMode { Plan, Goal, Default },
    MessageType { Default, Steer, Queue },
    Preset { Creator, Ptc, Minimal, Standard },
    TriggerType { Auto, Manual },
    ClickPosition { Footer, Sidebar },
    SidebarEntry { NewSession, Plugin, Cron, More },
    SidebarPosition { Sidebar, SidebarMore, Titlebar },
    Region { Sidebar, Conversation, Rightbar },
    MoreAction { BrowsePlugins, CreatePlugin },
    PluginType { Plugin, Bundle },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(crate = "dsh_prelude::serde", untagged)]
pub enum PresetCategory {
    Known(Preset),
    Other(OtherPreset),
}

categories! { OtherPreset { Other } }

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct SessionId(pub String);

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct MessageId(pub String);

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(
    crate = "dsh_prelude::serde",
    tag = "eventName",
    content = "attributes",
    rename_all = "snake_case"
)]
pub enum Event {
    DesktopAppLaunch {},
    AuthPageView {},
    AuthPageClick {
        button_name: AuthButton,
    },
    ApiKeySaveClick {},
    OnboardingPageView {
        page_name: OnboardingPage,
    },
    OnboardingPageClick {
        page_name: OnboardingPage,
        button_name: OnboardingButton,
        #[serde(skip_serializing_if = "Option::is_none")]
        selected_content: Option<SelectedContent>,
    },
    OnboardingPopupView {
        popup_name: Popup,
    },
    OnboardingPopupClick {
        popup_name: Popup,
        button_name: PopupButton,
    },
    DesktopUpgradeClick {},
    DesktopUpgradeDownloadResult {
        is_success: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        error_reason: Option<String>,
    },
    DesktopUpgradeInstallRestartClick {},
    SendButtonClick {
        #[serde(skip_serializing_if = "Option::is_none")]
        session_id: Option<SessionId>,
        #[serde(skip_serializing_if = "Option::is_none")]
        model_name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        thinking_effort: Option<String>,
        run_mode: RunMode,
        msg_type: MessageType,
        is_new_session: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent_preset: Option<PresetCategory>,
    },
    ModelSwitch {
        #[serde(skip_serializing_if = "Option::is_none")]
        session_id: Option<SessionId>,
        switch_from: String,
        switch_to: String,
    },
    ThinkingLevelSwitch {
        #[serde(skip_serializing_if = "Option::is_none")]
        session_id: Option<SessionId>,
        switch_from: String,
        switch_to: String,
        model_name: String,
    },
    ContextCompression {
        session_id: SessionId,
        trigger_type: TriggerType,
    },
    BranchSessionClick {
        session_id: SessionId,
        parent_session_id: SessionId,
        #[serde(skip_serializing_if = "Option::is_none")]
        parent_message_id: Option<MessageId>,
        click_position: ClickPosition,
    },
    SidebarMenuClick {
        menu_name: SidebarEntry,
        #[serde(skip_serializing_if = "Option::is_none")]
        position: Option<SidebarPosition>,
    },
    MoreMenuItemClick {
        region: Region,
        action: MoreAction,
    },
    AgentPresetSwitch {
        switch_from: PresetCategory,
        switch_to: Preset,
        code_work_view_enabled: bool,
    },
    CodeWorkViewToggle {
        is_enabled: bool,
    },
    PluginToggle {
        plugin_name: String,
        plugin_type: PluginType,
        is_enabled: bool,
        is_builtin: bool,
    },
    PluginAddButtonClick {},
    PluginInstallClick {
        input_value: String,
    },
    InstallPluginResult {
        input_value: String,
        is_success: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        error_reason: Option<String>,
        duration: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        plugin_name: Option<String>,
    },
    ConfirmUninstallPlugin {
        plugin_name: String,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ProductEvent {
    #[serde(flatten)]
    pub event: Event,
    pub timestamp: u64,
}

#[derive(Default)]
pub struct Identity {
    pub device_id: Option<String>,
    pub user_id: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct Telemetry {
    pub event_name: String,
    pub body: String,
    pub attributes: Map<String, Value>,
    pub timestamp: u64,
}

impl ProductEvent {
    pub(crate) fn telemetry(
        self,
        environment: &Environment,
        identity: &Identity,
        app_version: Option<&str>,
    ) -> serde_json::Result<Telemetry> {
        #[derive(Deserialize)]
        #[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
        struct Fields {
            event_name: String,
            attributes: Map<String, Value>,
        }

        let Fields {
            event_name,
            mut attributes,
        } = serde_json::from_value(serde_json::to_value(self.event)?)?;
        attributes.extend(environment.attributes());
        for (key, value) in [
            ("device_id", identity.device_id.as_deref()),
            ("user_id", identity.user_id.as_deref()),
            ("app_version", app_version),
        ] {
            if let Some(value) = value {
                attributes.insert(key.into(), value.into());
            }
        }
        Ok(Telemetry {
            body: event_name.clone(),
            event_name,
            attributes,
            timestamp: self.timestamp,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn event_envelope_round_trips_and_omits_unselected_fields() {
        let raw = json!({
            "eventName": "send_button_click", "timestamp": 50,
            "attributes": { "run_mode": "plan", "msg_type": "steer", "is_new_session": false,
                "agent_preset": "other", "message_body": "must not leave the client" }
        });
        let event: ProductEvent = serde_json::from_value(raw).unwrap();
        assert_eq!(
            serde_json::to_value(event).unwrap(),
            json!({
                "eventName": "send_button_click", "timestamp": 50,
                "attributes": { "run_mode": "plan", "msg_type": "steer", "is_new_session": false, "agent_preset": "other" }
            })
        );
    }
}
