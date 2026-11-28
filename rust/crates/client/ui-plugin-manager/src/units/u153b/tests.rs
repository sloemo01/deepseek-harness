use super::{effects::*, manager::Manager, protocol::*, state::*};

fn manager() -> Manager {
    let mut id = 0;
    Manager::new(
        None,
        move || {
            id += 1;
            RequestId(id.to_string())
        },
        str::cmp,
    )
}

fn error(message: &str) -> TransportError {
    TransportError {
        code: "disconnect".into(),
        message: message.into(),
    }
}

fn open(manager: &mut Manager) -> Ticket {
    let effects = manager.act(Action::OpenInstall, 0);
    let [Effect::ReadRegistries(ticket)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    *ticket
}

fn prepare(manager: &mut Manager, spec: &str) -> Ticket {
    let registry = open(manager);
    manager.receive(Event::Registries(registry, Ok(Registries::default())), 1);
    manager.act(Action::EditInstall(spec.into()), 2);
    let effects = manager.act(Action::RunInstall, 3);
    let [Effect::RememberRegistry(_), Effect::Inspect { ticket, .. }] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    *ticket
}

fn accept(manager: &mut Manager, ticket: Ticket) -> RequestId {
    let accepted = AcceptedSpec {
        kind: SpecKind::Registry,
        name: Some("example".into()),
        version: Some("1.0.0".into()),
        description: None,
        bundle: Some(true),
        registry: None,
        host: None,
    };
    let effects = manager.receive(Event::Inspected(ticket, Ok(Ok(accepted))), 4);
    let [
        Effect::Install {
            request,
            enabled: false,
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("{effects:?}");
    };
    request.clone()
}

fn download_result(application: Application) -> ChangeResult {
    ChangeResult {
        application,
        restart_reason: None,
        stage: Stage::Install,
        enabled: Some(false),
        error: None,
        package_result: None,
        bundle: Some("example".into()),
        version: Some("1.0.0".into()),
        pending_builds: Vec::new(),
        approved_builds: Vec::new(),
        registries: None,
        failed_at: None,
    }
}

fn chunk(request: RequestId, text: &str) -> Event {
    Event::Log(LogChunk {
        request_id: Some(request),
        job_id: "job".into(),
        argv: vec!["pnpm".into(), "add".into()],
        cwd: "/profile".into(),
        text: text.into(),
        exit_code: None,
    })
}

#[test]
fn coalesces_inventory_and_keeps_empty_cached_success_on_refresh_failure() {
    let mut manager = manager();
    assert_eq!(manager.host_changed(), vec![Effect::InvalidateDetails]);
    let started = manager.act(Action::Ensure, 0);
    let [Effect::ReadInventory(first)] = started.as_slice() else {
        panic!("{started:?}");
    };
    assert!(manager.act(Action::Load, 1).is_empty());
    assert_eq!(
        manager.receive(Event::Inventory(*first, Ok(true)), 2),
        vec![Effect::ReadPackages(*first)]
    );
    let rerun = manager.receive(Event::Packages(*first, Ok((Vec::new(), Vec::new()))), 3);
    let [Effect::ReadInventory(second)] = rerun.as_slice() else {
        panic!("{rerun:?}");
    };
    assert_ne!(first, second);
    assert!(
        manager
            .receive(Event::Inventory(*first, Ok(false)), 4)
            .is_empty()
    );
    manager.receive(Event::Inventory(*second, Ok(true)), 5);
    manager.receive(Event::Packages(*second, Ok((Vec::new(), Vec::new()))), 6);
    assert_eq!(manager.snapshot().status, Status::Ready);
    let refresh = manager.act(Action::Refresh, 10);
    let [Effect::ReadInventory(refresh)] = refresh.as_slice() else {
        panic!("{refresh:?}");
    };
    let timer = manager.receive(Event::Inventory(*refresh, Err(error("offline"))), 25);
    let [
        Effect::WaitRefresh {
            ticket,
            delay_ms: 385,
        },
    ] = timer.as_slice()
    else {
        panic!("{timer:?}");
    };
    assert_eq!(manager.snapshot().refresh_status, RefreshStatus::Refreshing);
    manager.receive(Event::RefreshTimer(*ticket), 410);
    assert_eq!(manager.snapshot().status, Status::Ready);
    assert_eq!(manager.snapshot().refresh_status, RefreshStatus::Idle);
    assert_eq!(
        manager.snapshot().notice.as_ref().unwrap().kind,
        NoticeKind::RefreshFailed
    );
}

#[test]
fn waits_for_mirror_probe_only_if_registry_choice_is_untouched() {
    for manual in [false, true] {
        let mut manager = manager();
        let ticket = open(&mut manager);
        let mirror = "https://registry.npmmirror.com/".to_owned();
        let probe = manager.receive(
            Event::Registries(
                ticket,
                Ok(Registries {
                    registry: None,
                    fallback_registries: vec![mirror.clone()],
                    resolved: Some("https://REGISTRY.NPMJS.ORG".into()),
                }),
            ),
            1,
        );
        assert_eq!(probe, vec![Effect::ProbeFastest(ticket)]);
        let custom = "https://private.example".to_owned();
        if manual {
            manager.act(
                Action::ChooseRegistry(RegistryChoice::Custom(format!(" {custom} "))),
                2,
            );
        }
        manager.act(Action::EditInstall("example".into()), 3);
        let immediate = manager.act(Action::RunInstall, 4);
        let after_probe = manager.receive(Event::Fastest(ticket, Ok(Some(mirror.clone()))), 5);
        let effects = if manual {
            assert!(after_probe.is_empty());
            immediate
        } else {
            assert!(immediate.is_empty());
            after_probe
        };
        let [
            Effect::RememberRegistry(choice),
            Effect::Inspect {
                registry: Some(registry),
                ..
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        assert_eq!(registry, if manual { &custom } else { &mirror });
        assert_eq!(choice.selected().as_ref(), Some(registry));
    }
}

#[test]
fn retries_cancellation_overtaking_host_acceptance_and_discards_late_reply() {
    let mut manager = manager();
    let inspection = prepare(&mut manager, "example");
    let request = accept(&mut manager, inspection);
    let cancelling = manager.act(Action::CloseInstall, 5);
    let [Effect::CancelInstall(_, first)] = cancelling.as_slice() else {
        panic!("{cancelling:?}");
    };
    assert!(!manager.snapshot().install.open);
    manager.receive(
        Event::Cancelled(request.clone(), *first, Ok(Cancellation::NotRunning)),
        6,
    );
    assert_eq!(
        manager
            .snapshot()
            .install
            .failure
            .as_ref()
            .unwrap()
            .uncertainty,
        Some(Uncertainty::Acceptance)
    );
    let retry = manager.receive(chunk(request.clone(), "starting"), 7);
    let [Effect::CancelInstall(_, second)] = retry.as_slice() else {
        panic!("{retry:?}");
    };
    assert_ne!(first, second);
    manager.act(Action::OpenInstall, 8);
    assert!(manager.snapshot().install.open);
    assert_eq!(manager.snapshot().install.runs[0].output, "starting");
    manager.receive(
        Event::Cancelled(request.clone(), *second, Ok(Cancellation::Cancelled)),
        9,
    );
    manager.receive(
        Event::Installed(request, Ok(download_result(Application::Applied))),
        10,
    );
    assert_eq!(manager.snapshot().install.phase, InstallPhase::Idle);
    assert_eq!(manager.snapshot().install.spec, "example");
    assert!(manager.snapshot().install.runs.is_empty());
    assert_eq!(
        manager.snapshot().notice.as_ref().unwrap().kind,
        NoticeKind::Cancelled
    );
}

#[test]
fn waits_for_result_after_disconnect_and_reports_unknown_only_after_host_absence() {
    let mut manager = manager();
    let inspection = prepare(&mut manager, "example");
    let request = accept(&mut manager, inspection);
    let waiting = manager.receive(Event::Installed(request.clone(), Err(error("lost"))), 5);
    assert_eq!(waiting, vec![Effect::WaitForInstall(request.clone())]);
    assert_eq!(manager.snapshot().install.phase, InstallPhase::Unconfirmed);
    manager.receive(
        Event::Reconciled(request.clone(), Err(error("still offline"))),
        6,
    );
    assert_eq!(manager.snapshot().install.phase, InstallPhase::Unconfirmed);
    assert_eq!(
        manager.act(Action::ReconcileInstall, 7),
        vec![Effect::WaitForInstall(request.clone())]
    );
    manager.receive(Event::Reconciled(request, Ok(None)), 8);
    assert_eq!(manager.snapshot().install.phase, InstallPhase::Unknown);
}

#[test]
fn binds_interleaved_terminal_output_to_request_and_keeps_late_first_chunk() {
    let mut manager = manager();
    let inspection = prepare(&mut manager, "example");
    let request = accept(&mut manager, inspection);
    manager.receive(chunk(RequestId("other".into()), "wrong"), 5);
    assert!(manager.snapshot().install.runs.is_empty());
    manager.receive(
        Event::Installed(request.clone(), Ok(download_result(Application::Failed))),
        6,
    );
    manager.receive(chunk(request.clone(), "first"), 7);
    let Event::Log(mut second) = chunk(request, " second") else {
        unreachable!();
    };
    second.exit_code = Some(Some(7));
    manager.receive(Event::Log(second), 8);
    let run = &manager.snapshot().install.runs[0];
    assert_eq!(run.command, "pnpm add");
    assert_eq!(run.output, "first second");
    assert_eq!(run.exit_code, Some(Some(7)));
}

#[test]
fn abort_and_disposal_reject_stale_inspection_and_never_report_raw_spec_to_analytics() {
    let mut manager = manager();
    manager.set_analytics_enabled(true);
    let opened = manager.act(Action::OpenInstall, 0);
    let [
        Effect::Analytics(Analytics::AddClick),
        Effect::ReadRegistries(registry),
    ] = opened.as_slice()
    else {
        panic!("{opened:?}");
    };
    manager.receive(Event::Registries(*registry, Ok(Registries::default())), 1);
    manager.act(
        Action::EditInstall("https://user:secret@example.com/file.tgz".into()),
        2,
    );
    let effects = manager.act(Action::RunInstall, 3);
    let [
        Effect::Analytics(Analytics::InstallClick { input }),
        Effect::RememberRegistry(_),
        Effect::Inspect { ticket, .. },
    ] = effects.as_slice()
    else {
        panic!("{effects:?}");
    };
    assert_eq!(input, "[url]");
    let effects = manager.act(Action::CloseInstall, 4);
    let [
        Effect::Analytics(Analytics::InstallResult {
            input,
            error_reason: Some(reason),
            success: false,
            ..
        }),
        Effect::AbortInspect(aborted),
    ] = effects.as_slice()
    else {
        panic!("{effects:?}");
    };
    assert_eq!(input, "[url]");
    assert_eq!(reason, "user_cancelled");
    assert_eq!(aborted, ticket);
    assert!(
        manager
            .receive(Event::Inspected(*ticket, Err(error("late"))), 5)
            .is_empty()
    );
    assert_eq!(
        manager.act(Action::Dispose, 6),
        vec![Effect::DisposeDetails]
    );
    assert!(manager.act(Action::OpenInstall, 7).is_empty());
}

fn bundle(name: &str, availability: Availability) -> Bundle<BundleRow> {
    Bundle {
        name: name.into(),
        official: false,
        availability,
        install_target: None,
        version: Some("1.0.0".into()),
        description: None,
        meta: None,
        installed: availability == Availability::Profile,
        listed_by_default: None,
        source: None,
        optional: false,
        removable: true,
        update: Some(UpdateKind::Registry),
        enabled: false,
        read_only_reason: None,
        error: None,
        rows: Vec::new(),
    }
}

#[test]
fn refresh_checks_registry_packages_serially_in_display_order() {
    let mut manager = manager();
    let started = manager.act(Action::Refresh, 0);
    let [Effect::ReadInventory(first)] = started.as_slice() else {
        panic!("{started:?}");
    };
    manager.receive(Event::Inventory(*first, Ok(true)), 1);
    let effects = manager.receive(
        Event::Packages(
            *first,
            Ok((
                vec![
                    bundle("@example/dsh-host-zed", Availability::Profile),
                    bundle("dsh-ui-alpha", Availability::Profile),
                ],
                Vec::new(),
            )),
        ),
        2,
    );
    let [Effect::ListVersions { ticket, package }] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert_eq!(package, "dsh-ui-alpha");
    let effects = manager.receive(Event::Versions(*ticket, Err(error("lookup failed"))), 3);
    let [Effect::ListVersions { ticket, package }] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert_eq!(package, "@example/dsh-host-zed");
    let effects = manager.receive(Event::Versions(*ticket, Err(error("lookup failed"))), 500);
    assert!(effects.is_empty());
    assert_eq!(manager.snapshot().refresh_status, RefreshStatus::Idle);
}

#[test]
fn catalog_selection_preserves_exact_version_and_pending_approval_on_retry() {
    let mut manager = manager();
    let mut entry = bundle("example", Availability::Missing);
    entry.install_target = Some(InstallTarget {
        spec: "example@1.2.3".into(),
        version: "1.2.3".into(),
    });
    let started = manager.act(Action::Ensure, 0);
    let [Effect::ReadInventory(ticket)] = started.as_slice() else {
        panic!("{started:?}");
    };
    manager.receive(Event::Inventory(*ticket, Ok(true)), 1);
    manager.receive(Event::Packages(*ticket, Ok((vec![entry], Vec::new()))), 2);
    let effects = manager.act(
        Action::SetEnabled {
            package: "example".into(),
            enabled: true,
        },
        3,
    );
    let [Effect::ReadRegistries(ticket)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    let effects = manager.receive(Event::Registries(*ticket, Ok(Registries::default())), 4);
    let [
        Effect::RememberRegistry(_),
        Effect::Install {
            request,
            spec,
            enabled: true,
            save_exact: Some(true),
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("{effects:?}");
    };
    assert_eq!(spec, "example@1.2.3");
    let mut result = download_result(Application::Failed);
    result.pending_builds = vec!["dep".into()];
    manager.receive(Event::Installed(request.clone(), Ok(result)), 5);
    let retried = manager.act(Action::ApproveBuildsAndRetry, 6);
    let [
        Effect::Install {
            request: new,
            spec,
            enabled: true,
            save_exact: Some(true),
            approved_builds: Some(builds),
            ..
        },
    ] = retried.as_slice()
    else {
        panic!("{retried:?}");
    };
    assert_ne!(request, new);
    assert_eq!(spec, "example@1.2.3");
    assert_eq!(builds, &["dep"]);
}

#[test]
fn update_retains_unique_host_steps_and_rechecks_after_refresh_even_when_reply_is_lost() {
    let mut manager = manager();
    let effects = manager.act(Action::CheckVersions("example".into()), 0);
    let [Effect::ListVersions { ticket, .. }] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    manager.receive(
        Event::Versions(
            *ticket,
            Ok(VersionList::Listed {
                installed: "1.0.0".into(),
                registry: None,
                attempts: Vec::new(),
                versions: Vec::new(),
                omitted: 0,
            }),
        ),
        1,
    );
    manager.act(
        Action::OpenUpdate {
            package: "example".into(),
            version: "1.1.0".into(),
        },
        2,
    );
    let effects = manager.act(Action::RunUpdate, 3);
    let [
        Effect::Update {
            request,
            source: UpdateSource::Registry(None),
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("{effects:?}");
    };
    manager.act(Action::CloseUpdate, 4);
    for step in [
        UpdateStep::Checking,
        UpdateStep::Installing,
        UpdateStep::Installing,
        UpdateStep::Restoring,
    ] {
        manager.receive(Event::UpdateProgress(request.clone(), step), 5);
    }
    let effects = manager.receive(Event::Updated(request.clone(), Err(error("lost"))), 6);
    let [Effect::ReadInventory(read)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    let update = manager.snapshot().update.as_ref().unwrap();
    assert_eq!(
        update.steps,
        [
            UpdateStep::Checking,
            UpdateStep::Installing,
            UpdateStep::Restoring
        ]
    );
    assert!(matches!(update.phase, UpdatePhase::Done(Err(_))));
    manager.receive(Event::Inventory(*read, Ok(true)), 7);
    let effects = manager.receive(
        Event::Packages(
            *read,
            Ok((vec![bundle("example", Availability::Profile)], Vec::new())),
        ),
        8,
    );
    assert!(
        matches!(effects.as_slice(), [Effect::ListVersions { package, .. }] if package == "example")
    );
}
