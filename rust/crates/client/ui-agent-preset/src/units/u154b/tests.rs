use std::cell::RefCell;
use std::rc::Rc;

use dsh_ui_prelude::Locale;
use dsh_ui_prelude::async_trait;
use dsh_ui_prelude::futures::executor::block_on;
use dsh_ui_prelude::serde_json::{Value, json};

use super::display::{is_built_in_preset, preset_display_text};
use super::locale::{self, AgentPresetCopy, KEYS, PresetCopy};
use super::remote::{AgentPresetsRemote, SettingsRemote};
use super::seat_store::{AgentPresetSeatController, SeatError, SeatSession};
use super::section_store::{AgentPresetSectionController, SectionStatus};
use super::settings_store::{AgentPresetSettingsController, RosterStatus};
use super::store::SnapshotStore;
use super::types::*;

#[derive(Default)]
struct Fake {
    rows: RefCell<Vec<AgentPresetRow>>,
    list_error: RefCell<Option<RemoteError>>,
    select_error: RefCell<Option<RemoteError>>,
    selects: RefCell<Vec<String>>,
    writes: RefCell<Vec<(String, Value, Option<u64>)>>,
}

fn row(id: &str, is_default: bool) -> AgentPresetRow {
    AgentPresetRow {
        id: id.into(),
        is_default,
        name: None,
        description: None,
        broken: None,
    }
}

#[async_trait(?Send)]
impl AgentPresetsRemote for Fake {
    async fn list(&self) -> RemoteResult<AgentPresetRoster> {
        match self.list_error.borrow().clone() {
            Some(error) => Err(error),
            None => Ok(AgentPresetRoster {
                presets: self.rows.borrow().clone(),
            }),
        }
    }
    async fn read(&self, id: &str) -> RemoteResult<AgentPresetDocument> {
        Ok(AgentPresetDocument {
            agent_preset: id.into(),
            content: "[]\n".into(),
            name: None,
            description: None,
        })
    }
    async fn select(&self, _session: &SessionId, preset: &str) -> RemoteResult<String> {
        self.selects.borrow_mut().push(preset.into());
        match self.select_error.borrow().clone() {
            Some(error) => Err(error),
            None => Ok(preset.into()),
        }
    }
}

#[async_trait(?Send)]
impl SettingsRemote for Fake {
    async fn update(&self, ns: &str, patch: Value, revision: Option<u64>) -> RemoteResult<Value> {
        self.writes
            .borrow_mut()
            .push((ns.into(), patch.clone(), revision));
        let id = patch["selectedDefault"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        for row in self.rows.borrow_mut().iter_mut() {
            row.is_default = row.id == id;
        }
        Ok(json!({}))
    }
}

#[test]
fn every_language_carries_every_key() {
    assert_eq!(KEYS.len(), 47);
    for language in Locale::ALL {
        assert_eq!(
            locale::dictionary(language).count(),
            KEYS.len(),
            "{language:?}"
        );
    }
    let en = AgentPresetCopy { locale: Locale::En };
    assert_eq!(en.t("nav"), "Agent presets");
    assert_eq!(
        AgentPresetCopy { locale: Locale::Zh }.t("inUse"),
        "新任务默认"
    );
    assert_eq!(
        en.t_with(
            "switchRefused",
            &[("name", "PTC mode"), ("reason", "locked")]
        ),
        "Could not switch to PTC mode: locked"
    );
    assert!(
        en.t("guideStandardExplanation")
            .starts_with("### How it works\n\n")
    );
}

#[test]
fn shipped_presets_localize_and_declared_metadata_does_not() {
    let zh = AgentPresetCopy { locale: Locale::Zh };
    let text = preset_display_text("standard", None, None, &zh);
    assert_eq!(text.name, "标准模式");
    assert!(is_built_in_preset("cordis", None));
    assert!(!is_built_in_preset("standard", Some("Mine")));
    let named = preset_display_text("standard", Some("我的标准"), Some("团队"), &zh);
    assert_eq!(
        (named.name.as_str(), named.description.as_deref()),
        ("我的标准", Some("团队"))
    );
    assert_eq!(
        preset_display_text("bare", None, None, &zh).description,
        None
    );
}

#[test]
fn roster_store_filters_broken_and_treats_unavailable_as_empty() {
    let fake = Rc::new(Fake::default());
    *fake.rows.borrow_mut() = vec![
        row("standard", true),
        AgentPresetRow {
            broken: Some("bad".into()),
            ..row("x", false)
        },
    ];
    let controller = AgentPresetSettingsController::new(fake.clone());
    block_on(controller.load());
    let state = controller.store.snapshot();
    assert_eq!(state.status, RosterStatus::Ready);
    assert_eq!(state.options, vec![AgentPresetOption::bare("standard")]);
    *fake.list_error.borrow_mut() = Some(RemoteError::new(INVOCATION_UNAVAILABLE, "absent"));
    block_on(controller.load());
    assert_eq!(
        controller.store.snapshot().status,
        RosterStatus::Unavailable
    );
    *fake.list_error.borrow_mut() = Some(RemoteError::new("gateway/internal", "host down"));
    block_on(controller.load());
    assert_eq!(
        controller.store.snapshot().error.as_deref(),
        Some("host down")
    );
}

fn seat(fake: &Rc<Fake>, session: Option<SeatSession>) -> AgentPresetSeatController {
    AgentPresetSeatController::new(
        fake.clone(),
        Rc::new(move || session.clone()),
        Default::default(),
    )
}

fn blank(preset: &str) -> Option<SeatSession> {
    Some(SeatSession {
        id: SessionId("s1".into()),
        blank: true,
        agent_preset: Some(preset.into()),
    })
}

#[test]
fn seat_stages_applies_once_and_refuses_with_bare_cause() {
    let fake = Rc::new(Fake::default());
    *fake.rows.borrow_mut() = vec![row("standard", true), row("minimal", false)];
    let unbound = seat(&fake, None);
    block_on(unbound.load());
    assert_eq!(unbound.store().snapshot().current, "standard");
    block_on(unbound.select("minimal"));
    assert!(fake.selects.borrow().is_empty());
    block_on(unbound.load());
    assert_eq!(unbound.store().snapshot().current, "minimal");

    let bound = seat(&fake, blank("standard"));
    block_on(bound.load());
    block_on(bound.select("minimal"));
    block_on(bound.apply());
    assert_eq!(*fake.selects.borrow(), vec!["minimal".to_owned()]);

    let mut error = RemoteError::new("agent-preset/locked", "frame");
    error.details = json!({ "reason": "already started" });
    *fake.select_error.borrow_mut() = Some(error);
    let refused = seat(&fake, blank("standard"));
    block_on(refused.load());
    block_on(refused.select("minimal"));
    let state = refused.store().snapshot();
    assert_eq!(state.current, "standard");
    let Some(SeatError::Refusal(refusal)) = state.error.clone() else {
        panic!("refusal")
    };
    assert_eq!(
        (refusal.preset.id.as_str(), refusal.reason.as_str()),
        ("minimal", "already started")
    );
    refused.dismiss_refusal(&SeatError::Refusal(refusal));
    assert_eq!(
        refused.store().snapshot().error,
        Some(SeatError::Message("already started".into()))
    );
}

#[test]
fn section_writes_default_and_resets_hidden_builtin() {
    let fake = Rc::new(Fake::default());
    *fake.rows.borrow_mut() = vec![row("standard", false), row("minimal", true)];
    let form = SnapshotStore::new(PresetFormSnapshot {
        status: ConfigFormStatus::Ready,
        writable: true,
        revision: Some(7),
    });
    let section = AgentPresetSectionController::new(
        fake.clone(),
        fake.clone(),
        Rc::new(form),
        Rc::new(AgentPresetCopy::default()),
    );
    block_on(section.reconcile_coding_tools(&|| true));
    assert_eq!(
        *fake.writes.borrow(),
        vec![(
            "agent-preset-registry".to_owned(),
            json!({ "selectedDefault": "standard" }),
            Some(7)
        )]
    );
    block_on(section.reconcile_coding_tools(&|| true));
    assert_eq!(fake.writes.borrow().len(), 1);
    block_on(section.make_default("minimal", None));
    assert_eq!(fake.writes.borrow()[1].2, None);
    assert_eq!(section.store().snapshot().status, SectionStatus::Ready);

    *fake.rows.borrow_mut() = vec![row("minimal", true)];
    block_on(section.reconcile_coding_tools(&|| true));
    assert_eq!(
        section.store().snapshot().error.as_deref(),
        Some(AgentPresetCopy::default().t("standardUnavailable").as_str())
    );

    block_on(section.view("mine"));
    assert_eq!(
        section
            .store()
            .snapshot()
            .view
            .as_ref()
            .map(|v| v.title.as_str()),
        Some("mine")
    );
    section.close_view();
    assert!(section.store().snapshot().view.is_none());
}
