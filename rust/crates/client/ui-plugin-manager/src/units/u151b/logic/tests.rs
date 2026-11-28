//! Behavior tests for the ported page logic, keyed to the oracle sentences.

use super::super::super::u153b::{
    protocol::{
        AcceptedSpec, Availability, Bundle, BundleRow, ErrorCode, FailureKind as FK,
        FiberPhase as FP, InstallTarget, PluginVersion, SpecKind, Stage, VersionList,
    },
    state::{Attempts, InstallFailure, InstallSubject},
};
use super::*;

fn row(enabled: bool, phase: Option<FP>) -> PackageRow {
    PackageRow {
        declared: BundleRow {
            entry_id: None,
            row_id: "row".into(),
            module_name: "mod".into(),
            meta: None,
        },
        enabled,
        phase,
        diagnostic: None,
        read_only_reason: None,
    }
}

fn pkg(name: &str) -> PackageView {
    Bundle {
        name: name.into(),
        official: false,
        availability: Availability::Profile,
        install_target: None,
        version: None,
        description: None,
        meta: None,
        installed: false,
        listed_by_default: None,
        source: None,
        optional: false,
        removable: false,
        update: None,
        enabled: false,
        read_only_reason: None,
        error: None,
        rows: vec![],
    }
}

fn echo_t(key: &str, values: &[(&str, &str)]) -> String {
    if values.is_empty() {
        key.to_owned()
    } else {
        format!(
            "{key}({})",
            values
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(",")
        )
    }
}

#[test]
fn rows_running_detects_any_enabled_row() {
    let mut bundle = pkg("a");
    assert!(!rows_running(&bundle));
    bundle.rows.push(row(false, None));
    assert!(!rows_running(&bundle));
    bundle.rows.push(row(true, Some(FP::Active)));
    assert!(rows_running(&bundle));
}

#[test]
fn optional_bundle_ranking_matches_oracle_order() {
    // EXTENSION_BUNDLES members rank first in their order.
    assert_eq!(
        optional_bundle_rank("@deepseek-ai/dsh-experimental-voice-input-bundle"),
        0
    );
    // Unranked bundles sit right after the extensions.
    assert_eq!(optional_bundle_rank("unranked"), EXTENSION_BUNDLES.len());
    // Held-back bundles rank after a one-slot gap, in MORE_BUNDLES order.
    assert_eq!(
        optional_bundle_rank("@deepseek-ai/dsh-subagent-claude-code"),
        EXTENSION_BUNDLES.len() + 1 + MORE_BUNDLES.len() - 1
    );
    // The sort is stable and keyed: extensions first, held-back last.
    let mut a = pkg("@deepseek-ai/dsh-subagent-codex");
    a.official = true;
    let mut b = pkg("@deepseek-ai/dsh-experimental-voice-input-bundle");
    b.official = true;
    let mut c = pkg("unranked");
    c.official = true;
    let ordered = order_optional_bundles(&[a.clone(), b.clone(), c.clone()]);
    assert_eq!(
        ordered.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        vec![
            "@deepseek-ai/dsh-experimental-voice-input-bundle",
            "unranked",
            "@deepseek-ai/dsh-subagent-codex"
        ]
    );
}

#[test]
fn pinned_to_main_list_follows_more_bundles_and_enablement() {
    let mut bundle = pkg("@deepseek-ai/dsh-subagent-codex");
    assert!(!pinned_to_main_list(&bundle));
    bundle.enabled = true;
    assert!(pinned_to_main_list(&bundle));
    let other = pkg("@deepseek-ai/dsh-experimental-voice-input-bundle");
    assert!(pinned_to_main_list(&other));
}

#[test]
fn toast_hold_scales_with_utf16_length_and_clamps() {
    assert_eq!(toast_hold_ms(""), 3_000);
    assert_eq!(toast_hold_ms("a"), 3_000);
    assert_eq!(toast_hold_ms(&"x".repeat(38)), 3040);
    assert_eq!(toast_hold_ms(&"x".repeat(100)), 8_000);
    // Astral characters count as two UTF-16 units, as `text.length` does.
    assert_eq!(toast_hold_ms("😀"), 3_000);
    assert_eq!(toast_hold_ms(&"😀".repeat(50)), 8_000);
}

#[test]
fn parts_summary_lists_total_then_present_states() {
    let rows = vec![
        row(true, Some(FP::Active)),
        row(true, Some(FP::Active)),
        row(false, None),
        row(true, Some(FP::Failed)),
    ];
    assert_eq!(
        parts_summary(&rows, &echo_t),
        "partsCountTotal(count=4) · partsCountRunning(count=2) · partsCountOff(count=1) · partsCountFailed(count=1)"
    );
    let quiet = vec![row(false, None)];
    assert_eq!(
        parts_summary(&quiet, &echo_t),
        "partsCountTotal(count=1) · partsCountOff(count=1)"
    );
}

#[test]
fn row_state_text_prefers_off_then_idle_then_phase() {
    assert_eq!(
        row_state_text(&row(false, Some(FP::Active)), &echo_t),
        "partOff"
    );
    assert_eq!(row_state_text(&row(true, None), &echo_t), "rowStateIdle");
    assert_eq!(
        row_state_text(&row(true, Some(FP::Loading)), &echo_t),
        "rowPhaseLoading"
    );
    assert_eq!(
        row_state_text(&row(true, Some(FP::Unloading)), &echo_t),
        "rowPhaseUnloading"
    );
    assert_eq!(row_dot_state(&row(false, Some(FP::Active))), DotState::Idle);
    assert_eq!(row_dot_state(&row(true, None)), DotState::Idle);
    assert_eq!(row_dot_state(&row(true, Some(FP::Active))), DotState::Done);
    assert_eq!(row_dot_state(&row(true, Some(FP::Failed))), DotState::Error);
    assert_eq!(
        row_dot_state(&row(true, Some(FP::Loading))),
        DotState::Ongoing
    );
    assert_eq!(row_dot_state(&row(true, Some(FP::Pending))), DotState::Idle);
}

#[test]
fn package_status_prefers_not_running_then_problem() {
    use super::super::super::u153b::protocol::ManagementError;
    let error = || ManagementError {
        code: ErrorCode::OperationError,
        diagnostic: None,
        incompatible: vec![],
    };
    let mut bundle = pkg("a");
    assert_eq!(package_status(&bundle), PackageStatus::Disabled);
    bundle.enabled = true;
    assert_eq!(package_status(&bundle), PackageStatus::Running);
    // Enabled with an error but no live entries is not running.
    bundle.error = Some(error());
    assert_eq!(package_status(&bundle), PackageStatus::NotRunning);
    // A live entry turns it into a plain problem.
    let mut live = row(true, Some(FP::Active));
    live.declared.entry_id = Some(super::super::super::u153b::protocol::EntryId("e".into()));
    bundle.rows.push(live);
    assert_eq!(package_status(&bundle), PackageStatus::Problem);
    // A failed row of an enabled bundle is a problem even without an error.
    let mut other = pkg("b");
    other.enabled = true;
    other.rows.push(row(true, Some(FP::Failed)));
    assert_eq!(package_status(&other), PackageStatus::Problem);
    // Disabled bundle with an error is a problem, not not-running.
    let mut third = pkg("c");
    third.error = Some(error());
    assert_eq!(package_status(&third), PackageStatus::Problem);
    assert_eq!(status_tag_key(PackageStatus::Running), None);
    assert_eq!(
        status_tag_key(PackageStatus::NotRunning),
        Some("statusNotRunning")
    );
}

#[test]
fn update_available_follows_install_target_rules() {
    let mut bundle = pkg("a");
    assert!(!update_available(&bundle));
    bundle.install_target = Some(InstallTarget {
        spec: "a@2.0.0".into(),
        version: "2.0.0".into(),
    });
    // Not installed yet: no update.
    bundle.version = Some("1.0.0".into());
    assert!(!update_available(&bundle));
    bundle.installed = true;
    // Not removable: no update.
    assert!(!update_available(&bundle));
    bundle.removable = true;
    assert!(update_available(&bundle));
    // Same version: no update unless the link spec moved.
    bundle.version = Some("2.0.0".into());
    assert!(!update_available(&bundle));
    bundle.install_target = Some(InstallTarget {
        spec: "link:../new".into(),
        version: "2.0.0".into(),
    });
    bundle.source = Some("link:../old".into());
    assert!(update_available(&bundle));
    bundle.source = Some("link:../new".into());
    assert!(!update_available(&bundle));
}

#[test]
fn input_problem_sentence_names_all_registries_only_for_multi_registry_network() {
    let problem = InputError {
        problem: "network".into(),
        reason: "offline".into(),
        registries: Some(vec![None, Some("https://registry.npmmirror.com/".into())]),
    };
    let text = input_problem_sentence(&problem, &echo_t, None);
    assert!(text.starts_with("installProblemNetworkAll(registries="));
    let single = InputError {
        problem: "network".into(),
        reason: "offline".into(),
        registries: Some(vec![None]),
    };
    assert_eq!(
        input_problem_sentence(&single, &echo_t, None),
        "installProblemNetwork(reason=offline)"
    );
    assert_eq!(
        input_problem_sentence(
            &InputError {
                problem: "not-a-bundle".into(),
                reason: String::new(),
                registries: None,
            },
            &echo_t,
            None,
        ),
        "installProblemNotBundle(reason=)"
    );
}

fn subject(host: Option<&str>) -> InstallSubject {
    InstallSubject {
        spec: "spec".into(),
        accepted: AcceptedSpec {
            kind: SpecKind::Registry,
            name: Some("pkg".into()),
            version: Some("1.0.0".into()),
            description: None,
            bundle: None,
            registry: None,
            host: host.map(str::to_owned),
        },
        bundled: false,
        selection: None,
        save_exact: None,
    }
}

#[test]
fn failure_text_walks_the_oracle_order() {
    // No failure object reads as the generic sentence.
    assert_eq!(failure_text(None, &echo_t, None), "installFailureGeneric");
    // Kind-classified failure.
    let failure = InstallFailure {
        kind: Some(FK::DiskFull),
        ..InstallFailure::default()
    };
    assert_eq!(
        failure_text(Some(&failure), &echo_t, None),
        "installFailureDiskFull"
    );
    // Build-blocked without names reads the manual sentence.
    let failure = InstallFailure {
        kind: Some(FK::BuildBlocked),
        ..InstallFailure::default()
    };
    assert_eq!(
        failure_text(Some(&failure), &echo_t, None),
        "installFailureBuildBlockedManual"
    );
    // With pending builds the kind sentence wins.
    let failure = InstallFailure {
        kind: Some(FK::BuildBlocked),
        pending_builds: vec!["x".into()],
        ..InstallFailure::default()
    };
    assert_eq!(
        failure_text(Some(&failure), &echo_t, None),
        "installFailureBuildBlocked"
    );
    // Spec-host network failure names the host.
    let failure = InstallFailure {
        kind: Some(FK::Network),
        failed_at: Some(FailureSite::SpecHost),
        ..InstallFailure::default()
    };
    let mut install = InstallState::default();
    install.subject = Some(subject(Some("github.com")));
    assert_eq!(
        failure_text(Some(&failure), &echo_t, Some(&install)),
        "installFailureNetworkHost(host=github.com)"
    );
    // Registry failure with several registries asked names them all.
    let failure = InstallFailure {
        kind: Some(FK::Network),
        failed_at: Some(FailureSite::Registry),
        ..InstallFailure::default()
    };
    let mut install = InstallState::default();
    install.attempts = Some(Attempts {
        registries: vec![None, Some("https://r2".into())],
        total: 2,
    });
    assert!(
        failure_text(Some(&failure), &echo_t, Some(&install))
            .starts_with("installFailureNetworkAll(registries=")
    );
    // Reason-only failure echoes the reason.
    let failure = InstallFailure {
        reason: "boom".into(),
        ..InstallFailure::default()
    };
    assert_eq!(failure_text(Some(&failure), &echo_t, None), "boom");
    // Empty everything with enable stage reads as failed-enabling.
    let failure = InstallFailure {
        stage: Some(Stage::Enable),
        enabled: Some(true),
        ..InstallFailure::default()
    };
    assert_eq!(
        failure_text(Some(&failure), &echo_t, None),
        "installFailedEnabling"
    );
    let failure = InstallFailure::default();
    assert_eq!(
        failure_text(Some(&failure), &echo_t, None),
        "installFailureGeneric"
    );
}

#[test]
fn subject_card_lines_prefer_confirmed_then_subject() {
    use super::super::super::u153b::state::ConfirmedSpec;
    let subj = subject(None);
    let lines = subject_card_lines(&subj, None, &echo_t);
    assert_eq!(lines.title, "pkg");
    assert!(!lines.show_spec);
    assert_eq!(lines.version.as_deref(), Some("1.0.0"));
    let confirmed = ConfirmedSpec {
        title: "Tab Title".into(),
        version: "2.0.0".into(),
    };
    let lines = subject_card_lines(&subj, Some(&confirmed), &echo_t);
    assert_eq!(lines.title, "Tab Title");
    assert!(lines.show_spec);
    // The subject's own version wins over the confirmed one.
    assert_eq!(lines.version.as_deref(), Some("1.0.0"));
}

#[test]
fn listed_packages_applies_hidden_and_eligibility_rules() {
    let hidden = pkg("@deepseek-ai/dsh-base");
    assert!(listed_packages(&[hidden]).is_empty());
    // Unlisted-by-default bundles need enablement, installation or running rows.
    let mut quiet = pkg("x");
    quiet.official = true;
    quiet.listed_by_default = Some(false);
    assert!(listed_packages(&[quiet.clone()]).is_empty());
    let mut enabled = quiet.clone();
    enabled.enabled = true;
    assert_eq!(listed_packages(&[enabled]).len(), 1);
    let mut running = quiet.clone();
    running.rows.push(row(true, Some(FP::Active)));
    assert_eq!(listed_packages(&[running]).len(), 1);
    // Non-official bundles must be installed or erroneous.
    let mine = pkg("mine");
    assert!(listed_packages(&[mine]).is_empty());
    let mut installed = pkg("mine");
    installed.installed = true;
    assert_eq!(listed_packages(&[installed]).len(), 1);
}

#[test]
fn version_update_reads_only_done_checks() {
    assert_eq!(version_update(None), None);
    assert_eq!(version_update(Some(&VersionCheck::Checking)), None);
    let list = VersionList::Listed {
        installed: "1.0.0".into(),
        registry: None,
        attempts: vec![],
        versions: vec![
            PluginVersion {
                version: "2.0.0-beta".into(),
                published_at: None,
                tags: vec![],
                prerelease: true,
                deprecated: None,
                bundle: true,
                incompatible: None,
            },
            PluginVersion {
                version: "1.5.0".into(),
                published_at: None,
                tags: vec![],
                prerelease: false,
                deprecated: None,
                bundle: true,
                incompatible: None,
            },
        ],
        omitted: 0,
    };
    let check = VersionCheck::Done {
        list,
        checked_at: 0,
    };
    // The prerelease is skipped; the first installable stable wins.
    assert_eq!(version_update(Some(&check)), Some("1.5.0"));
}

#[test]
fn updates_note_waits_for_every_registry_check() {
    let mut bundle = pkg("a");
    bundle.update = Some(UpdateKind::Registry);
    let versions = BTreeMap::new();
    assert_eq!(updates_note(&[&bundle], &versions, &echo_t), None);
    let mut versions = BTreeMap::new();
    versions.insert("a".to_owned(), VersionCheck::Checking);
    assert_eq!(updates_note(&[&bundle], &versions, &echo_t), None);
    // A non-registry package contributes no check, so the note is empty.
    let plain = pkg("b");
    assert_eq!(updates_note(&[&plain], &BTreeMap::new(), &echo_t), None);
}
