//! Platform-neutral presentation derivation for the Remote connection section.
//!
//! These pure projections encode the JSX conditional/render decisions without any GPUI
//! dependency, so both the native adapter and a future browser adapter share them.

use super::super::u134a::RemoteConnectionUnavailable;
use super::types::{
    LoginLinkPhase, LoginLinkState, RemoteConnectionFailure, RemoteConnectionPhase,
    RemoteConnectionState,
};

/// Deployment prerequisite banner/introduction projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionNoticeModel {
    Hidden,
    Description,
    Caution { message: String, steps: Vec<String> },
}

/// QR card projection exactly matching the JSX conditional tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrLoginCardModel {
    pub busy: bool,
    pub http: bool,
    pub visible_ticket_url: Option<String>,
    pub show_qr_preview: bool,
    pub show_details: bool,
    pub regenerate: bool,
    pub show_qr_body: bool,
    pub show_cancel: bool,
    pub remaining_seconds: u64,
    pub expired_notice: bool,
    pub settled_notice: Option<RemoteConnectionPhase>,
    pub error: Option<RemoteConnectionFailure>,
    pub show_retry: bool,
    pub progress_label: Option<RemoteConnectionPhase>,
}

/// Access-address card projection exactly matching the JSX conditional tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessAddressCardModel {
    pub deployment_url: Option<String>,
    pub displayed_url: Option<String>,
    pub credential_url: Option<String>,
    pub http: bool,
    pub copy_disabled: bool,
    pub show_credential_warning: bool,
    pub error: Option<RemoteConnectionFailure>,
    pub show_retry: bool,
}

/// Initial loading projection for the complete section.
pub fn section_initial_loading(state: &RemoteConnectionState) -> bool {
    state.phase == RemoteConnectionPhase::Loading && state.deployment.is_none()
}

/// Split an unavailable-host translation into its first paragraph and ordered steps.
pub fn connection_notice(
    state: &RemoteConnectionState,
    translate: impl Fn(&str) -> String,
) -> ConnectionNoticeModel {
    let Some(deployment) = &state.deployment else {
        return ConnectionNoticeModel::Hidden;
    };
    match deployment.availability {
        Ok(()) => ConnectionNoticeModel::Description,
        Err(reason) => {
            let key = match reason {
                RemoteConnectionUnavailable::UnreachableHost => "unreachable-host",
                RemoteConnectionUnavailable::UntrustedHost => "untrusted-host",
            };
            let translated = translate(key);
            let mut lines = translated.split('\n').map(str::to_owned);
            let message = lines.next().unwrap_or_default();
            ConnectionNoticeModel::Caution {
                message,
                steps: lines.collect(),
            }
        }
    }
}

/// Project QR visibility, busy state, notices, countdown, and actions.
pub fn qr_login_card(state: &RemoteConnectionState) -> QrLoginCardModel {
    let busy = matches!(
        state.phase,
        RemoteConnectionPhase::Loading
            | RemoteConnectionPhase::Creating
            | RemoteConnectionPhase::Cancelling
    );
    let http = state
        .deployment
        .as_ref()
        .is_some_and(|deployment| deployment.url.starts_with("http:"));
    let visible_ticket = if state.phase == RemoteConnectionPhase::Pending {
        state.ticket.as_ref()
    } else {
        None
    };
    let show_qr_preview = visible_ticket.is_some() || busy;
    let show_details = visible_ticket.is_some() || state.retain_details;
    let regenerate = state.ticket.is_some()
        || state.retain_details
        || matches!(
            state.phase,
            RemoteConnectionPhase::Used
                | RemoteConnectionPhase::Expired
                | RemoteConnectionPhase::Replaced
        );
    let show_qr_body = !matches!(
        state.phase,
        RemoteConnectionPhase::Ready | RemoteConnectionPhase::Cancelled
    );
    let show_retry = matches!(
        state.error,
        Some(RemoteConnectionFailure::LoadFailed | RemoteConnectionFailure::StatusFailed)
    );
    QrLoginCardModel {
        busy,
        http,
        visible_ticket_url: visible_ticket.map(|ticket| ticket.url.clone()),
        show_qr_preview,
        show_details,
        regenerate,
        show_qr_body,
        show_cancel: state.ticket.is_some() || state.phase == RemoteConnectionPhase::Creating,
        remaining_seconds: state.remaining_seconds,
        expired_notice: state.phase == RemoteConnectionPhase::Expired,
        settled_notice: matches!(
            state.phase,
            RemoteConnectionPhase::Used | RemoteConnectionPhase::Replaced
        )
        .then_some(state.phase),
        error: state.error,
        show_retry,
        progress_label: busy.then_some(state.phase),
    }
}

/// Project clean/tokenized address selection, clipboard enablement, warning, and retry state.
pub fn access_address_card(
    connection: &RemoteConnectionState,
    link: &LoginLinkState,
) -> AccessAddressCardModel {
    let deployment = connection.deployment.as_ref();
    let credential_url = if deployment.is_some_and(|deployment| deployment.login_url_allowed) {
        link.url.clone()
    } else {
        None
    };
    let deployment_url = deployment.map(|deployment| deployment.url.clone());
    AccessAddressCardModel {
        displayed_url: credential_url.clone().or_else(|| deployment_url.clone()),
        deployment_url,
        show_credential_warning: credential_url.is_some() && link.copied,
        credential_url,
        http: deployment.is_some_and(|deployment| deployment.url.starts_with("http:")),
        copy_disabled: link.phase == LoginLinkPhase::Copying,
        error: connection.error,
        show_retry: connection.error.is_some()
            && !connection
                .deployment
                .as_ref()
                .is_some_and(|deployment| deployment.available()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u134a::{RemoteConnectionStatus, RemoteLoginState, RemoteLoginTicket};
    use crate::units::u134c::types::{LoginLinkPhase, LoginLinkState};

    fn deployment() -> RemoteConnectionStatus {
        RemoteConnectionStatus {
            url: "http://192.0.2.8/".into(),
            availability: Ok(()),
            login_url_allowed: true,
            ticket: RemoteLoginState::Pending,
            poll_interval_ms: 1_000,
        }
    }

    #[test]
    fn qr_projection_matches_pending_jsx_tree() {
        let mut state = RemoteConnectionState {
            deployment: Some(deployment()),
            phase: RemoteConnectionPhase::Pending,
            ticket: Some(RemoteLoginTicket {
                id: "id".into(),
                url: "http://192.0.2.8/?token=secret".into(),
                lifetime_ms: 60_000,
            }),
            error: None,
            remaining_seconds: 42,
            retain_details: false,
        };
        let model = qr_login_card(&state);
        assert_eq!(
            model.visible_ticket_url.as_deref(),
            Some("http://192.0.2.8/?token=secret")
        );
        assert!(model.show_qr_preview && model.show_details && model.show_cancel);
        assert!(model.http);
        state.phase = RemoteConnectionPhase::Creating;
        state.ticket = None;
        let busy = qr_login_card(&state);
        assert!(busy.busy && busy.show_qr_preview && !busy.show_details);
    }

    #[test]
    fn access_projection_prefers_allowed_credential_url() {
        let connection = RemoteConnectionState {
            deployment: Some(deployment()),
            ..Default::default()
        };
        let link = LoginLinkState {
            url: Some("http://192.0.2.8/?token=secret".into()),
            phase: LoginLinkPhase::Ready,
            copied: true,
            notice: None,
            sequence: 1,
        };
        let model = access_address_card(&connection, &link);
        assert_eq!(
            model.displayed_url.as_deref(),
            Some("http://192.0.2.8/?token=secret")
        );
        assert!(model.show_credential_warning);
    }

    #[test]
    fn unavailable_notice_splits_steps() {
        let mut state = RemoteConnectionState {
            deployment: Some(deployment()),
            ..Default::default()
        };
        state.deployment.as_mut().unwrap().availability =
            Err(RemoteConnectionUnavailable::UnreachableHost);
        assert_eq!(
            connection_notice(&state, |_| "first\nsecond\nthird".into()),
            ConnectionNoticeModel::Caution {
                message: "first".into(),
                steps: vec!["second".into(), "third".into()],
            }
        );
    }
}
