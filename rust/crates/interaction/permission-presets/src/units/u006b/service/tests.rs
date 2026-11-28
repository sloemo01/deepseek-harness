//! Oracle-driven behavior tests, ported from
//! `packages/interaction/permission-presets/tests/permission-presets.spec.ts`
//! and `projection.spec.ts`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};

use dsh_core::ids::SessionId;
use futures::FutureExt as _;
use serde_json::{Value, json};

use super::*;
use crate::units::u006b::session::{MemorySession, SessionEventView};

impl std::fmt::Debug for MemorySessions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemorySessions").finish_non_exhaustive()
    }
}

struct MemorySessions {
    sessions: Mutex<HashMap<SessionId, Arc<dyn PermissionSession>>>,
}

impl MemorySessions {
    fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
        }
    }

    fn insert(&self, session: Arc<MemorySession>) {
        self.sessions
            .lock()
            .expect("sessions poisoned")
            .insert(session.id(), session);
    }
}

impl LiveSessions for MemorySessions {
    fn get(&self, id: &SessionId) -> Option<Arc<dyn PermissionSession>> {
        self.sessions
            .lock()
            .expect("sessions poisoned")
            .get(id)
            .cloned()
    }
}

fn mounted(
    config: PermissionPresetsConfig,
) -> Result<(Arc<PermissionPresetService>, Arc<MemorySessions>), PermissionError> {
    mounted_with(
        config,
        Some(SandboxMode::WorkspaceWrite),
        Some(ApprovalPolicy::Ask),
    )
}

fn mounted_with(
    config: PermissionPresetsConfig,
    shell: Option<SandboxMode>,
    approval: Option<ApprovalPolicy>,
) -> Result<(Arc<PermissionPresetService>, Arc<MemorySessions>), PermissionError> {
    let sessions = Arc::new(MemorySessions::new());
    let service = Arc::new(PermissionPresetService::new(
        config,
        shell,
        approval,
        sessions.clone(),
    )?);
    service.activate(&[])?;
    Ok((service, sessions))
}

fn empty_config() -> PermissionPresetsConfig {
    PermissionPresetsConfig::empty()
}

fn fresh(id: &str) -> Arc<MemorySession> {
    Arc::new(MemorySession::new(SessionId::from(id)))
}

fn event_pairs(session: &MemorySession) -> Vec<(String, Value)> {
    session
        .events()
        .into_iter()
        .map(|event| (event.kind, event.data))
        .collect()
}

fn admit_ok() -> AutoAdmit {
    Arc::new(|| Ok(()))
}

#[test]
fn advertises_the_table_in_declaration_order_and_resolves_bundles() {
    let (service, _) = mounted(empty_config()).unwrap();
    assert_eq!(
        service.names(),
        vec!["workspace-write", "danger-full-access"]
    );
    assert_eq!(
        service.resolve("danger-full-access").unwrap().sandbox,
        SandboxMode::DangerFullAccess
    );
    let error = service.resolve("plan").unwrap_err();
    assert!(
        error.0.contains("unknown preset \"plan\""),
        "unexpected: {error}"
    );
}

#[test]
fn set_writes_through_one_preset_event_plus_both_knob_events() {
    let (service, _) = mounted(empty_config()).unwrap();
    let session = fresh("sess-set");
    service.set(session.as_ref(), "danger-full-access").unwrap();
    assert_eq!(
        event_pairs(&session),
        vec![
            (
                "permission/preset".to_owned(),
                json!({"preset": "danger-full-access"})
            ),
            (
                "sandbox/mode".to_owned(),
                json!({"mode": "danger-full-access"})
            ),
            ("approval/policy".to_owned(), json!({"policy": "never"})),
        ]
    );
}

#[test]
fn set_to_the_current_preset_is_a_noop() {
    let (service, _) = mounted(empty_config()).unwrap();
    let session = fresh("sess-noop");
    service.set(session.as_ref(), "workspace-write").unwrap();
    assert_eq!(event_pairs(&session), vec![]);
}

#[test]
fn reasserting_from_a_drifted_state_rerecords_and_repairs() {
    let (service, _) = mounted(empty_config()).unwrap();
    let session = fresh("sess-drift");
    service.set(session.as_ref(), "danger-full-access").unwrap();
    session.append("sandbox/mode", json!({"mode": "read-only"}));
    let baseline = session.events().len();
    service.set(session.as_ref(), "danger-full-access").unwrap();
    let tail: Vec<(String, Value)> = event_pairs(&session)[baseline..].to_vec();
    assert_eq!(
        tail,
        vec![
            (
                "permission/preset".to_owned(),
                json!({"preset": "danger-full-access"})
            ),
            (
                "sandbox/mode".to_owned(),
                json!({"mode": "danger-full-access"})
            ),
        ]
    );
}

#[test]
fn knob_state_matching_no_table_entry_derives_custom() {
    let (service, _) = mounted(empty_config()).unwrap();
    let session = fresh("sess-custom");
    session.append("sandbox/mode", json!({"mode": "read-only"}));
    assert_eq!(service.current(session.as_ref()).unwrap(), CUSTOM_PRESET);
    service.set(session.as_ref(), "danger-full-access").unwrap();
    assert_eq!(
        service.current(session.as_ref()).unwrap(),
        "danger-full-access"
    );
    assert!(service.resolve(CUSTOM_PRESET).is_err());
}

#[test]
fn fold_breaks_bundle_ties_and_stale_fold_falls_back_to_table_order() {
    let config = PermissionPresetsConfig {
        presets: Some(PresetTable::new(vec![
            (
                "workspace-write".to_owned(),
                PresetSpec {
                    sandbox: SandboxMode::WorkspaceWrite,
                    approval: ApprovalPolicy::Ask,
                    name: None,
                    description: None,
                },
            ),
            (
                "agentish".to_owned(),
                PresetSpec {
                    sandbox: SandboxMode::WorkspaceWrite,
                    approval: ApprovalPolicy::Ask,
                    name: None,
                    description: None,
                },
            ),
            (
                "danger-full-access".to_owned(),
                PresetSpec {
                    sandbox: SandboxMode::DangerFullAccess,
                    approval: ApprovalPolicy::Never,
                    name: None,
                    description: None,
                },
            ),
        ])),
        default_preset: volatile_constant(None),
    };
    let (service, _) = mounted(config).unwrap();
    let session = fresh("sess-tie");
    service.set(session.as_ref(), "agentish").unwrap();
    assert_eq!(service.current(session.as_ref()).unwrap(), "agentish");
    session.append("approval/policy", json!({"policy": "never"}));
    session.append("sandbox/mode", json!({"mode": "danger-full-access"}));
    assert_eq!(
        service.current(session.as_ref()).unwrap(),
        "danger-full-access"
    );
}

#[test]
fn auto_admission_runs_before_any_write_including_noop() {
    let (service, _) = mounted(empty_config()).unwrap();
    let admissions = Arc::new(AtomicUsize::new(0));
    let counter = admissions.clone();
    let _registration = service
        .register_auto(Arc::new(move || {
            counter.fetch_add(1, AtomicOrdering::SeqCst);
            Ok(())
        }))
        .unwrap();
    let session = fresh("sess-auto-admit");
    service.set(session.as_ref(), AUTO_PRESET).unwrap();
    assert_eq!(admissions.load(AtomicOrdering::SeqCst), 1);
    assert_eq!(
        event_pairs(&session),
        vec![
            ("permission/preset".to_owned(), json!({"preset": "auto"})),
            (
                "sandbox/mode".to_owned(),
                json!({"mode": "danger-full-access"})
            ),
        ]
    );
    assert_eq!(service.current(session.as_ref()).unwrap(), AUTO_PRESET);

    service.set(session.as_ref(), AUTO_PRESET).unwrap();
    assert_eq!(admissions.load(AtomicOrdering::SeqCst), 2);
    assert_eq!(session.events().len(), 2);
}

#[test]
fn admission_rejection_leaves_the_session_untouched() {
    let (service, _) = mounted(empty_config()).unwrap();
    let _registration = service
        .register_auto(Arc::new(|| Err("auto review is closing".to_owned())))
        .unwrap();
    let session = fresh("sess-auto-closed");
    let error = service.set(session.as_ref(), AUTO_PRESET).unwrap_err();
    assert!(error.0.contains("closing"), "unexpected: {error}");
    assert_eq!(event_pairs(&session), vec![]);
}

#[test]
fn switching_between_auto_and_full_access_through_identity_and_policy() {
    let (service, _) = mounted(empty_config()).unwrap();
    let _registration = service.register_auto(admit_ok()).unwrap();
    let session = fresh("shared-bundle-switch");
    service.set(session.as_ref(), AUTO_PRESET).unwrap();
    let baseline = session.events().len();

    service.set(session.as_ref(), "danger-full-access").unwrap();
    let tail: Vec<(String, Value)> = event_pairs(&session)[baseline..].to_vec();
    assert_eq!(
        tail,
        vec![
            (
                "permission/preset".to_owned(),
                json!({"preset": "danger-full-access"})
            ),
            ("approval/policy".to_owned(), json!({"policy": "never"})),
        ]
    );
    assert_eq!(
        service.current(session.as_ref()).unwrap(),
        "danger-full-access"
    );

    service.set(session.as_ref(), AUTO_PRESET).unwrap();
    assert_eq!(service.current(session.as_ref()).unwrap(), AUTO_PRESET);

    // A stored Auto identity also matches `never` — delegated children pin it.
    session.append("approval/policy", json!({"policy": "never"}));
    assert_eq!(service.current(session.as_ref()).unwrap(), AUTO_PRESET);
}

#[test]
fn duplicate_auto_registration_is_rejected() {
    let (service, _) = mounted(empty_config()).unwrap();
    let _registration = service.register_auto(admit_ok()).unwrap();
    let error = service.register_auto(admit_ok()).unwrap_err();
    assert!(
        error.0.contains("already registered"),
        "unexpected: {error}"
    );
}

#[test]
fn auto_publication_and_removal_never_touch_sessions() {
    let (service, _) = mounted(empty_config()).unwrap();
    let notifications = Arc::new(AtomicUsize::new(0));
    let counter = notifications.clone();
    service.add_catalog_listener(move || {
        counter.fetch_add(1, AtomicOrdering::SeqCst);
        Ok(())
    });

    assert_eq!(
        service
            .catalog()
            .unwrap()
            .options
            .iter()
            .map(|o| o.value.as_str())
            .collect::<Vec<_>>(),
        vec!["workspace-write", "danger-full-access"]
    );
    let registration = service.register_auto(admit_ok()).unwrap();
    assert_eq!(
        service
            .catalog()
            .unwrap()
            .options
            .iter()
            .map(|o| o.value.as_str())
            .collect::<Vec<_>>(),
        vec!["workspace-write", "danger-full-access", "auto"]
    );
    drop(registration);
    assert_eq!(
        service
            .catalog()
            .unwrap()
            .options
            .iter()
            .map(|o| o.value.as_str())
            .collect::<Vec<_>>(),
        vec!["workspace-write", "danger-full-access"]
    );
    let second = service.register_auto(admit_ok()).unwrap();
    assert_eq!(notifications.load(AtomicOrdering::SeqCst), 3);
    drop(second);
    assert_eq!(notifications.load(AtomicOrdering::SeqCst), 4);
    assert!(service.resolve(AUTO_PRESET).is_err());
}

#[test]
fn sync_listener_failures_are_contained() {
    let (service, _) = mounted(empty_config()).unwrap();
    service.add_catalog_listener(|| Err("sync non-error failed".to_owned()));
    service.add_catalog_listener(|| panic!("sync observer failed"));
    let seen = Arc::new(AtomicUsize::new(0));
    let counter = seen.clone();
    service.add_catalog_listener(move || {
        counter.fetch_add(1, AtomicOrdering::SeqCst);
        Ok(())
    });
    let _registration = service.register_auto(admit_ok()).unwrap();
    // Neither failure stopped the emission or the remaining listeners.
    assert_eq!(seen.load(AtomicOrdering::SeqCst), 1);
    assert!(service.names().iter().any(|n| n == AUTO_PRESET));
}

#[test]
fn auto_option_and_resolve_while_live() {
    let (service, _) = mounted(empty_config()).unwrap();
    let registration = service.register_auto(admit_ok()).unwrap();
    assert_eq!(
        service.resolve(AUTO_PRESET).unwrap(),
        PresetSpec {
            sandbox: SandboxMode::DangerFullAccess,
            approval: ApprovalPolicy::Ask,
            name: None,
            description: None,
        }
    );
    assert_eq!(
        service.option_of(AUTO_PRESET).unwrap(),
        PresetOption {
            value: AUTO_PRESET.to_owned(),
            name: AUTO_PRESET.to_owned(),
            description: None,
        }
    );
    drop(registration);
}

#[test]
fn option_of_presents_labels_fallbacks_and_custom() {
    let (service, _) = mounted(empty_config()).unwrap();
    assert_eq!(
        service.option_of("danger-full-access").unwrap(),
        PresetOption {
            value: "danger-full-access".to_owned(),
            name: "danger-full-access".to_owned(),
            description: Some("Full file access without approval prompts.".to_owned()),
        }
    );
    assert_eq!(
        service.option_of("custom").unwrap(),
        PresetOption {
            value: "custom".to_owned(),
            name: "Custom".to_owned(),
            description: Some(
                "Current sandbox and approval settings do not match a preset.".to_owned()
            ),
        }
    );
    assert!(service.option_of("plan").is_err());

    let bare = PermissionPresetsConfig {
        presets: Some(PresetTable::new(vec![(
            "plain".to_owned(),
            PresetSpec {
                sandbox: SandboxMode::WorkspaceWrite,
                approval: ApprovalPolicy::Ask,
                name: None,
                description: None,
            },
        )])),
        default_preset: volatile_constant(None),
    };
    let (bare_service, _) = mounted(bare).unwrap();
    assert_eq!(
        bare_service.option_of("plain").unwrap(),
        PresetOption {
            value: "plain".to_owned(),
            name: "plain".to_owned(),
            description: None,
        }
    );
}

#[test]
fn rejects_a_table_entry_named_custom() {
    let config = PermissionPresetsConfig {
        presets: Some(PresetTable::new(vec![(
            "custom".to_owned(),
            PresetSpec {
                sandbox: SandboxMode::ReadOnly,
                approval: ApprovalPolicy::Ask,
                name: None,
                description: None,
            },
        )])),
        default_preset: volatile_constant(None),
    };
    let error = mounted(config).unwrap_err();
    assert!(
        error
            .0
            .contains("reserved for the derived not-a-preset state"),
        "unexpected: {error}"
    );
}

#[test]
fn rejects_a_table_entry_named_auto() {
    let config = PermissionPresetsConfig {
        presets: Some(PresetTable::new(vec![(
            "auto".to_owned(),
            PresetSpec {
                sandbox: SandboxMode::DangerFullAccess,
                approval: ApprovalPolicy::Never,
                name: None,
                description: None,
            },
        )])),
        default_preset: volatile_constant(None),
    };
    let error = mounted(config).unwrap_err();
    assert!(
        error.0.contains("\"auto\" is reserved"),
        "unexpected: {error}"
    );
}

#[test]
fn rejects_a_non_confining_executor_at_load() {
    let error = mounted_with(empty_config(), None, Some(ApprovalPolicy::Ask)).unwrap_err();
    assert!(error.0.contains("does not confine"), "unexpected: {error}");
}

#[test]
fn requires_an_explicit_default_when_composition_defaults_match_no_preset() {
    let error = mounted_with(
        empty_config(),
        Some(SandboxMode::WorkspaceWrite),
        Some(ApprovalPolicy::Never),
    )
    .unwrap_err();
    assert!(
        error.0.contains("configure defaultPreset explicitly"),
        "unexpected: {error}"
    );
}

#[test]
fn composition_defaults_outside_the_table_still_derive_custom() {
    let config = PermissionPresetsConfig {
        presets: None,
        default_preset: volatile_constant(Some("workspace-write".to_owned())),
    };
    let (service, _) = mounted_with(
        config,
        Some(SandboxMode::WorkspaceWrite),
        Some(ApprovalPolicy::Never),
    )
    .unwrap();
    let session = fresh("sess-defaults-custom");
    assert_eq!(service.current(session.as_ref()).unwrap(), CUSTOM_PRESET);
}

#[test]
fn reads_an_approval_standin_as_the_ask_default() {
    let (service, _) =
        mounted_with(empty_config(), Some(SandboxMode::WorkspaceWrite), None).unwrap();
    let session = fresh("sess-standin");
    service.set(session.as_ref(), "workspace-write").unwrap();
    assert_eq!(event_pairs(&session), vec![]);
    assert_eq!(
        service.current(session.as_ref()).unwrap(),
        "workspace-write"
    );
}

#[test]
fn not_ready_reads_fail_until_activation() {
    let sessions: Arc<MemorySessions> = Arc::new(MemorySessions::new());
    let service = PermissionPresetService::new(
        empty_config(),
        Some(SandboxMode::WorkspaceWrite),
        Some(ApprovalPolicy::Ask),
        sessions,
    )
    .unwrap();
    let session = fresh("pending");
    let error = service.current(session.as_ref()).unwrap_err();
    assert!(error.0.contains("not ready"), "unexpected: {error}");
}

#[test]
fn pins_the_default_into_a_fresh_session() {
    let (service, _) = mounted(empty_config()).unwrap();
    let session = fresh("fresh-pin");
    service.pin_initial_permission(session.as_ref()).unwrap();
    assert_eq!(
        event_pairs(&session),
        vec![
            (
                "permission/preset".to_owned(),
                json!({"preset": "workspace-write"})
            ),
            (
                "sandbox/mode".to_owned(),
                json!({"mode": "workspace-write"})
            ),
            ("approval/policy".to_owned(), json!({"policy": "ask"})),
        ]
    );
    assert_eq!(
        service.current(session.as_ref()).unwrap(),
        "workspace-write"
    );
}

#[test]
fn a_live_default_change_only_pins_future_sessions() {
    let mutable_default = Arc::new(Mutex::new(Some("workspace-write".to_owned())));
    let backing = mutable_default.clone();
    let config = PermissionPresetsConfig {
        presets: None,
        default_preset: Arc::new(move || backing.lock().expect("default poisoned").clone()),
    };
    let (service, _) = mounted(config).unwrap();
    let first = fresh("first");
    service.pin_initial_permission(first.as_ref()).unwrap();
    assert_eq!(service.current(first.as_ref()).unwrap(), "workspace-write");

    *mutable_default.lock().expect("default poisoned") = Some("danger-full-access".to_owned());
    assert_eq!(service.default_preset().unwrap(), "danger-full-access");
    let second = fresh("second");
    service.pin_initial_permission(second.as_ref()).unwrap();
    assert_eq!(service.current(first.as_ref()).unwrap(), "workspace-write");
    assert_eq!(
        service.current(second.as_ref()).unwrap(),
        "danger-full-access"
    );
    assert_eq!(
        event_pairs(&second)
            .iter()
            .map(|(kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        vec!["permission/preset", "sandbox/mode", "approval/policy"]
    );
}

#[test]
fn seeded_empty_sessions_preserve_composition_defaults() {
    let mutable_default = volatile_constant(Some("danger-full-access".to_owned()));
    let config = PermissionPresetsConfig {
        presets: None,
        default_preset: mutable_default,
    };
    let (service, _) = mounted(config).unwrap();
    let session = MemorySession::seeded(
        SessionId::from("empty-resumed"),
        vec![SessionEventView {
            kind: "session/end-seed".to_owned(),
            data: json!({}),
        }],
    );
    service.pin_initial_permission(&session).unwrap();
    assert_eq!(service.current(&session).unwrap(), "workspace-write");
    assert_eq!(
        event_pairs(&session)
            .iter()
            .map(|(kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        vec![
            "session/end-seed",
            "permission/preset",
            "sandbox/mode",
            "approval/policy"
        ]
    );
}

#[test]
fn preserves_knob_overrides_and_fills_only_missing_facts() {
    let (service, _) = mounted(empty_config()).unwrap();
    let partial = MemorySession::seeded(
        SessionId::from("partial-resumed"),
        vec![
            SessionEventView {
                kind: "sandbox/mode".to_owned(),
                data: json!({"mode": "workspace-write"}),
            },
            SessionEventView {
                kind: "approval/policy".to_owned(),
                data: json!({"policy": "ask"}),
            },
        ],
    );
    service.pin_initial_permission(&partial).unwrap();
    let last = partial.events().last().expect("has events").clone();
    assert_eq!(last.kind, "permission/preset");
    assert_eq!(last.data, json!({"preset": "workspace-write"}));

    let custom = MemorySession::seeded(
        SessionId::from("custom-resumed"),
        vec![
            SessionEventView {
                kind: "sandbox/mode".to_owned(),
                data: json!({"mode": "read-only"}),
            },
            SessionEventView {
                kind: "approval/policy".to_owned(),
                data: json!({"policy": "never"}),
            },
        ],
    );
    service.pin_initial_permission(&custom).unwrap();
    assert_eq!(service.current(&custom).unwrap(), CUSTOM_PRESET);
    // Nothing was appended: both knobs were already durable and the unmatched
    // combination must be preserved.
    assert_eq!(custom.events().len(), 2);
}

#[test]
fn materializes_ask_when_seed_and_standin_omit_the_policy() {
    let (service, _) =
        mounted_with(empty_config(), Some(SandboxMode::WorkspaceWrite), None).unwrap();
    let partial = MemorySession::seeded(
        SessionId::from("approval-fallback-resumed"),
        vec![
            SessionEventView {
                kind: "session/end-seed".to_owned(),
                data: json!({}),
            },
            SessionEventView {
                kind: "sandbox/mode".to_owned(),
                data: json!({"mode": "workspace-write"}),
            },
        ],
    );
    service.pin_initial_permission(&partial).unwrap();
    let last = partial.events().last().expect("has events").clone();
    assert_eq!(last.kind, "approval/policy");
    assert_eq!(last.data, json!({"policy": "ask"}));
}

#[test]
fn persisted_auto_requires_the_live_integration() {
    let (service, _) = mounted(empty_config()).unwrap();
    let seed = vec![
        SessionEventView {
            kind: "permission/preset".to_owned(),
            data: json!({"preset": "auto"}),
        },
        SessionEventView {
            kind: "sandbox/mode".to_owned(),
            data: json!({"mode": "danger-full-access"}),
        },
        SessionEventView {
            kind: "approval/policy".to_owned(),
            data: json!({"policy": "never"}),
        },
    ];
    let session = MemorySession::seeded(SessionId::from("auto-without-integration"), seed.clone());
    let error = service.pin_initial_permission(&session).unwrap_err();
    assert!(
        error.0.contains("cannot restore preset \"auto\""),
        "unexpected: {error}"
    );

    let admissions = Arc::new(AtomicUsize::new(0));
    let counter = admissions.clone();
    let _registration = service
        .register_auto(Arc::new(move || {
            counter.fetch_add(1, AtomicOrdering::SeqCst);
            Ok(())
        }))
        .unwrap();
    service.pin_initial_permission(&session).unwrap();
    assert_eq!(admissions.load(AtomicOrdering::SeqCst), 1);
    assert_eq!(service.current(&session).unwrap(), AUTO_PRESET);
    // The stored identity is admitted, never rewritten.
    assert_eq!(
        session
            .events()
            .iter()
            .filter(|event| event.kind == "permission/preset")
            .count(),
        1
    );
}

#[test]
fn unknown_stored_default_fails_until_repaired() {
    // The stored default starts valid, then a settings update points it at
    // `auto`: settings defaults remain limited to the configured table even
    // while the Auto integration is live.
    let backing = Arc::new(Mutex::new(Some("workspace-write".to_owned())));
    let reader = backing.clone();
    let config = PermissionPresetsConfig {
        presets: None,
        default_preset: Arc::new(move || reader.lock().expect("default poisoned").clone()),
    };
    let sessions: Arc<MemorySessions> = Arc::new(MemorySessions::new());
    let service = Arc::new(
        PermissionPresetService::new(
            config,
            Some(SandboxMode::WorkspaceWrite),
            Some(ApprovalPolicy::Ask),
            sessions,
        )
        .expect("the initial stored default is valid"),
    );
    service.activate(&[]).unwrap();
    let _registration = service.register_auto(admit_ok()).unwrap();
    *backing.lock().expect("default poisoned") = Some("auto".to_owned());
    let error = service.default_preset().unwrap_err();
    assert!(
        error.0.contains("unknown default preset"),
        "unexpected: {error}"
    );
    *backing.lock().expect("default poisoned") = Some("workspace-write".to_owned());
    assert_eq!(service.default_preset().unwrap(), "workspace-write");
}

#[test]
fn command_reports_current_and_table_on_bare_invocation() {
    let (service, _) = mounted(empty_config()).unwrap();
    let session = fresh("cmd-bare");
    service.pin_initial_permission(session.as_ref()).unwrap();
    let outcome = service
        .handle_permission_command(session.as_ref(), "", |_| {})
        .unwrap();
    assert_eq!(
        outcome,
        CommandOutcome::Success(
            "current preset workspace-write (available: workspace-write, danger-full-access)"
                .to_owned()
        )
    );
}

#[test]
fn command_rejects_unknown_presets_without_writing() {
    let (service, _) = mounted(empty_config()).unwrap();
    let session = fresh("cmd-unknown");
    service.pin_initial_permission(session.as_ref()).unwrap();
    let before = session.events().len();
    let outcome = service
        .handle_permission_command(session.as_ref(), " yolo", |_| {})
        .unwrap();
    assert_eq!(
        outcome,
        CommandOutcome::Error(
            "unknown preset \"yolo\" (available: workspace-write, danger-full-access)".to_owned()
        )
    );
    assert_eq!(session.events().len(), before);
}

#[test]
fn command_switches_and_reports_the_plain_preset_name() {
    let (service, _) = mounted(empty_config()).unwrap();
    let session = fresh("cmd-switch");
    service.pin_initial_permission(session.as_ref()).unwrap();
    let mut approval_writes = Vec::new();
    // The oracle command path routes the knob through the approval service,
    // which writes the canonical session event AND queues its model-visible
    // notice; the writer here reproduces the event write plus a marker.
    let writer_session = session.clone();
    let outcome = service
        .handle_permission_command(session.as_ref(), "danger-full-access", |policy| {
            set_approval_policy(writer_session.as_ref(), policy);
            approval_writes.push(policy);
        })
        .unwrap();
    assert_eq!(
        outcome,
        CommandOutcome::Success("preset danger-full-access".to_owned())
    );
    assert_eq!(
        service.current(session.as_ref()).unwrap(),
        "danger-full-access"
    );
    // The caller-owned approval writer received the knob — the command path
    // routes through the approval service rather than the bare log append.
    assert_eq!(approval_writes, vec![ApprovalPolicy::Never]);
    assert!(
        session
            .events()
            .iter()
            .any(|event| event.kind == "approval/policy")
    );
}

#[test]
fn remote_set_switches_and_reads_back() {
    let (service, sessions) = mounted(empty_config()).unwrap();
    let session = fresh("set-preset-live");
    sessions.insert(session.clone());
    service.pin_initial_permission(session.as_ref()).unwrap();

    let selection = service
        .set_preset(&PermissionPresetSetRequest {
            session_id: session.id(),
            preset: "danger-full-access".to_owned(),
        })
        .unwrap();
    assert_eq!(selection.current_value, "danger-full-access");
    let last = session.events().last().expect("has events").clone();
    assert_eq!(last.kind, "approval/policy");
    assert_eq!(last.data, json!({"policy": "never"}));
}

#[test]
fn remote_set_same_preset_writes_nothing() {
    let (service, sessions) = mounted(empty_config()).unwrap();
    let session = fresh("set-preset-same");
    sessions.insert(session.clone());
    service.pin_initial_permission(session.as_ref()).unwrap();
    let before = session.events().len();
    let selection = service
        .set_preset(&PermissionPresetSetRequest {
            session_id: session.id(),
            preset: "workspace-write".to_owned(),
        })
        .unwrap();
    assert_eq!(selection.current_value, "workspace-write");
    assert_eq!(session.events().len(), before);
}

#[test]
fn remote_set_refuses_unknown_presets_and_absent_sessions() {
    let (service, sessions) = mounted(empty_config()).unwrap();
    let session = fresh("set-preset-unknown");
    sessions.insert(session.clone());
    service.pin_initial_permission(session.as_ref()).unwrap();
    let before = session.events().len();

    let error = service
        .set_preset(&PermissionPresetSetRequest {
            session_id: session.id(),
            preset: "plan".to_owned(),
        })
        .unwrap_err();
    assert_eq!(error.code, "gateway/bad-request");
    assert!(
        error.message.contains("unknown preset \"plan\""),
        "unexpected: {error:?}"
    );
    assert_eq!(session.events().len(), before);

    let error = service
        .set_preset(&PermissionPresetSetRequest {
            session_id: SessionId::from("set-preset-absent"),
            preset: "workspace-write".to_owned(),
        })
        .unwrap_err();
    assert_eq!(error.code, "gateway/bad-request");
    assert!(
        error
            .message
            .contains("no live session \"set-preset-absent\""),
        "unexpected: {error:?}"
    );
}

#[test]
fn wire_set_uses_the_direct_approval_write() {
    let (service, sessions) = mounted(empty_config()).unwrap();
    let session = fresh("set-preset-wire");
    sessions.insert(session.clone());
    service.pin_initial_permission(session.as_ref()).unwrap();
    service
        .set_preset(&PermissionPresetSetRequest {
            session_id: session.id(),
            preset: "danger-full-access".to_owned(),
        })
        .unwrap();
    assert!(
        session
            .events()
            .iter()
            .any(|event| event.kind == "approval/policy")
    );
}

#[test]
fn catalog_reports_defaults_from_the_configured_table_only() {
    let (service, _) = mounted(empty_config()).unwrap();
    let catalog = service.catalog().unwrap();
    assert_eq!(catalog.default_preset, "workspace-write");
    assert_eq!(catalog.options.len(), 2);
    assert_eq!(catalog.default_options.len(), 2);
    assert_eq!(catalog.options[0].value, "workspace-write");
    assert_eq!(
        catalog.options[0].description.as_deref(),
        Some(
            "Write inside the workspace and permitted temporary directories; wider retries require approval."
        )
    );

    let registration = service.register_auto(admit_ok()).unwrap();
    let catalog = service.catalog().unwrap();
    assert_eq!(catalog.options.len(), 3);
    // Auto is never eligible as a settings default.
    assert_eq!(catalog.default_options.len(), 2);
    drop(registration);
}

#[test]
fn wire_formats_are_exact() {
    let selection = PermissionSelection {
        current_value: "workspace-write".to_owned(),
    };
    assert_eq!(
        serde_json::to_value(&selection).unwrap(),
        json!({"currentValue": "workspace-write"})
    );
    let request = PermissionPresetSetRequest {
        session_id: SessionId::from("abc"),
        preset: "auto".to_owned(),
    };
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        json!({"sessionId": "abc", "preset": "auto"})
    );
    let option = PresetOption {
        value: "plain".to_owned(),
        name: "plain".to_owned(),
        description: None,
    };
    // A missing description is omitted from the wire form entirely.
    assert_eq!(
        serde_json::to_value(&option).unwrap(),
        json!({"value": "plain", "name": "plain"})
    );
}

#[test]
fn config_file_deserializes_in_declaration_order() {
    // Streaming deserialization preserves document order (round-tripping
    // through `Value` cannot: serde_json's map type sorts without the
    // preserve_order feature).
    let file: PermissionPresetsConfigFile = serde_json::from_str(
        r#"{"presets": {"zeta": {"sandbox": "read-only", "approval": "ask"}, "alpha": {"sandbox": "workspace-write", "approval": "ask"}}, "defaultPreset": "alpha"}"#,
    )
    .unwrap();
    let table = file.presets.expect("table present");
    assert_eq!(table.keys().collect::<Vec<_>>(), vec!["zeta", "alpha"]);
    assert_eq!(file.default_preset.as_deref(), Some("alpha"));
}

#[test]
fn seeded_legacy_sessions_gain_only_missing_facts() {
    let (service, _) = mounted(empty_config()).unwrap();
    let legacy = MemorySession::seeded(
        SessionId::from("legacy-resumed"),
        vec![
            SessionEventView {
                kind: "turn/start".to_owned(),
                data: json!({"turn": 1}),
            },
            SessionEventView {
                kind: "session/end-seed".to_owned(),
                data: json!({}),
            },
        ],
    );
    service.pin_initial_permission(&legacy).unwrap();
    assert_eq!(service.current(&legacy).unwrap(), "workspace-write");
    let legacy_events = legacy.events();
    let kinds: Vec<&str> = legacy_events[2..]
        .iter()
        .map(|event| event.kind.as_str())
        .collect();
    assert_eq!(
        kinds,
        vec!["permission/preset", "sandbox/mode", "approval/policy"]
    );
}

#[test]
fn async_listener_failures_are_contained() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let (service, _) = mounted(empty_config()).unwrap();
        service.add_async_catalog_listener(|| {
            async { Err("async observer failed".to_owned()) }.boxed()
        });
        let seen = Arc::new(AtomicUsize::new(0));
        let counter = seen.clone();
        service.add_async_catalog_listener(move || {
            let counter = counter.clone();
            async move {
                counter.fetch_add(1, AtomicOrdering::SeqCst);
                Ok(())
            }
            .boxed()
        });
        let registration = service.register_auto(admit_ok()).unwrap();
        // Let the spawned listener tasks run; neither failure stopped emission.
        tokio::task::yield_now().await;
        tokio::task::yield_now().await;
        assert_eq!(seen.load(AtomicOrdering::SeqCst), 1);
        drop(registration);
    });
}
