use super::*;
use dsh_extensions_plugin_recommendations::units::u102a::{Bundle, Decision};
use dsh_prelude::serde_json::json;
use std::{fs, path::Path, time::Duration};

struct App {
    root: LiveRoot,
    decision: watch::Sender<Option<Decision>>,
    installed: Mutex<Option<String>>,
}

impl Cards for App {
    fn current_root(&self, _: &str) -> Option<LiveRoot> {
        Some(self.root.clone())
    }
    fn proposal(&self, _: &LiveRoot, _: &CardId) -> Option<Proposal> {
        Some(Proposal {
            action: ACTION.into(),
            title: "Checklist".into(),
            brief: "Make a checklist".into(),
            details: json!({"slot":"sidebar-right", "initialContent":"Release"}),
        })
    }
    fn decision(&self, _: &LiveRoot, _: &CardId) -> Option<Decision> {
        self.decision.borrow().clone()
    }
    fn record(&self, _: &LiveRoot, decision: Decision) -> Result<()> {
        self.decision.send_replace(Some(decision));
        Ok(())
    }
}

impl PageCards for App {
    fn decisions(&self, root: &LiveRoot) -> Vec<Decision> {
        self.decision(root, &CardId("card".into()))
            .into_iter()
            .collect()
    }
    fn roots(&self) -> Vec<LiveRoot> {
        vec![self.root.clone()]
    }
    fn working_directory(&self, _: &LiveRoot) -> Option<PathBuf> {
        None
    }
}

#[async_trait]
impl Catalog for App {
    async fn list_bundles(&self) -> Result<Vec<Bundle>> {
        Ok(self
            .installed
            .lock()
            .unwrap()
            .iter()
            .map(|name| Bundle {
                name: name.clone(),
                title: None,
                description: None,
                fallback_description: None,
                official: false,
                optional: true,
                missing: false,
                read_only: false,
                error: false,
                enabled: true,
                installed: true,
            })
            .collect())
    }
}

impl PageManager for App {
    fn install(&self, bundle: ValidatedBundle) -> Result<BoxFuture<'static, Result<ChangeResult>>> {
        assert!(bundle.directory().join("view.json").is_file());
        *self.installed.lock().unwrap() = Some(bundle.name().into());
        Ok(Box::pin(async {
            Ok(ChangeResult {
                application: Application::Applied,
                error_code: None,
            })
        }))
    }
    fn remove(&self, name: &str) -> Result<BoxFuture<'static, Result<ChangeResult>>> {
        assert_eq!(self.installed.lock().unwrap().take().unwrap(), name);
        Ok(Box::pin(async {
            Ok(ChangeResult {
                application: Application::Applied,
                error_code: None,
            })
        }))
    }
}

struct Generator;

#[async_trait]
impl Creator for Generator {
    async fn create(
        &self,
        request: CreateRequest,
        _: watch::Receiver<Option<Stop>>,
    ) -> Result<bool> {
        assert_eq!(request.initial_content.as_deref(), Some("Release"));
        assert_eq!(request.location.slot, Slot::SidebarLeft);
        assert_eq!(
            request.location.custom_location.as_deref(),
            Some("My tools")
        );
        let name = request.package_name;
        fs::write(
            request.directory.join("package.json"),
            json!({
                "name": name, "version":"1.0.0", "dsh":{"bundle":{"patch":"./cordis.patch.yml"}}
            })
            .to_string(),
        )?;
        fs::write(
            request.directory.join("cordis.patch.yml"),
            format!("- insert: [{{id: '{name}:main', name: '{name}'}}]"),
        )?;
        fs::write(
            request.directory.join("view.json"),
            json!({"initialContent":request.initial_content}).to_string(),
        )?;
        Ok(true)
    }
    fn under_creator(&self, _: &str, _: Uuid) -> bool {
        false
    }
}

impl NativeEntries for App {
    fn validate(&self, directory: &Path, _: &Value, _: &[String]) -> Result<()> {
        let data: Value = serde_json::from_slice(&fs::read(directory.join("view.json"))?)?;
        assert_eq!(data["initialContent"], "Release");
        Ok(())
    }
}

#[tokio::test]
async fn create_undo_and_restore_keep_the_same_validated_profile_bundle() {
    let directory = tempfile::tempdir().unwrap();
    let root = LiveRoot {
        session_id: "root".into(),
        generation: 1,
    };
    let id = CardId("card".into());
    let (decision, mut decisions) = watch::channel(None);
    let app = Arc::new(App {
        root: root.clone(),
        decision,
        installed: Mutex::new(None),
    });
    let pages = Arc::new(PersonalizedPages::new(
        app.clone(),
        app.clone(),
        Arc::new(Generator),
        app.clone(),
        Directories {
            profile: directory.path().join("profile"),
            fallback_cwd: directory.path().join("workspace"),
        },
    ));
    assert!(matches!(
        pages
            .act(
                &root,
                &id,
                Verb::Create,
                Some(&json!({
                    "slot": "sidebar-left", "customLocation": " My tools "
                }))
            )
            .await
            .unwrap(),
        ActionResult::Accepted
    ));
    let installed = tokio::time::timeout(
        Duration::from_secs(5),
        decisions.wait_for(|decision| {
            decision
                .as_ref()
                .is_some_and(|decision| decision.phase == "installed")
        }),
    )
    .await
    .unwrap()
    .unwrap()
    .clone()
    .unwrap();
    let key = (root.session_id.clone(), id.clone());
    let done = pages
        .jobs
        .lock()
        .unwrap()
        .get(&key)
        .map(|job| job.done.clone());
    if let Some(mut done) = done {
        tokio::time::timeout(Duration::from_secs(5), done.wait_for(|done| *done))
            .await
            .unwrap()
            .unwrap();
    }
    let name = installed.data.unwrap()["bundleName"]
        .as_str()
        .unwrap()
        .to_owned();
    let retained = pages.profile_copy(reserved_id(&name).unwrap());
    assert!(
        matches!(pages.act(&root, &id, Verb::Undo, None).await.unwrap(),
        ActionResult::Settled { decision } if decision.phase == "removed")
    );
    assert!(app.list_bundles().await.unwrap().is_empty());
    assert!(retained.join("view.json").is_file());
    assert!(
        matches!(pages.act(&root, &id, Verb::Restore, None).await.unwrap(),
        ActionResult::Settled { decision } if decision.phase == "installed")
    );
    assert_eq!(app.list_bundles().await.unwrap()[0].name, name);
    pages.close().await;
}

#[test]
fn creator_prompt_matches_the_oracle_payload() {
    use crate::units::u100b::prompt;
    let request = CreateRequest {
        child_id: Uuid::new_v4(),
        parent: LiveRoot {
            session_id: "session".into(),
            generation: 1,
        },
        title: "Checklist".into(),
        brief: "Make a checklist".into(),
        initial_content: Some("Release".into()),
        location: Location {
            slot: Slot::SidebarRight,
            custom_location: None,
        },
        directory: PathBuf::from("/work/.dsh-created-plugins/id"),
        package_name: "@dsh-local/view-id".into(),
    };
    let payload = prompt::creator_prompt(&request, |file| format!("/pkg/references/{file}"));
    assert_eq!(payload["task"], prompt::TASK);
    assert_eq!(payload["title"], "Checklist");
    assert_eq!(payload["brief"], "Make a checklist");
    assert_eq!(payload["initialContent"], "Release");
    assert_eq!(payload["contentPolicy"], prompt::CONTENT_POLICY);
    assert_eq!(payload["location"], "sidebar-right");
    assert_eq!(payload["directory"], "/work/.dsh-created-plugins/id");
    assert_eq!(payload["packageName"], "@dsh-local/view-id");
    assert_eq!(payload["packaging"], prompt::PACKAGING);
    assert_eq!(payload["uiReference"], "/pkg/references/sidebar-right.md");
    assert_eq!(payload["locationPolicy"], prompt::LOCATION_POLICY_CHOSEN);
    assert_eq!(payload["lifecycle"], prompt::LIFECYCLE);
    assert_eq!(payload["completion"], prompt::COMPLETION);
    assert!(payload.get("uiReferences").is_none());

    let custom = CreateRequest {
        initial_content: None,
        location: Location {
            slot: Slot::Page,
            custom_location: Some("next to the input".into()),
        },
        ..request
    };
    let payload = prompt::creator_prompt(&custom, |file| format!("/pkg/references/{file}"));
    assert_eq!(
        payload["location"],
        json!({ "request": "next to the input" })
    );
    assert!(payload.get("initialContent").is_none());
    assert!(payload.get("contentPolicy").is_none());
    assert!(payload.get("uiReference").is_none());
    assert_eq!(
        payload["uiReferences"],
        json!([
            "/pkg/references/sidebar-right.md",
            "/pkg/references/session-tab.md",
            "/pkg/references/sidebar-entry.md"
        ])
    );
    assert_eq!(payload["locationPolicy"], prompt::LOCATION_POLICY_CUSTOM);
    assert_eq!(
        prompt::output_schema(),
        json!({
            "type": "object",
            "properties": { "ready": { "type": "boolean" } },
            "required": ["ready"],
            "additionalProperties": false,
        })
    );
    for file in prompt::REFERENCE_FILES {
        assert!(prompt::reference_contents(file).unwrap().starts_with("# "));
    }
    assert!(prompt::reference_contents("main-page.md").is_some());
    assert_eq!(prompt::reference_file(Slot::Page), "session-tab.md");
    assert_eq!(
        prompt::reference_file(Slot::SidebarLeft),
        "sidebar-entry.md"
    );
}
