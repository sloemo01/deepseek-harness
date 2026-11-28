//! Shared directory application catalog, preference, and launch carrier for controls and menus.

use std::{cell::RefCell, rc::Rc};

use dsh_client_store::cell::SnapshotStore;
use dsh_prelude::{futures::future::LocalBoxFuture, serde_json};

use super::{
    applications::{app_label_key, routes},
    outcome::{OpenInAppOutcome, OpenInAppPathFailure},
};

/// Shared launch status for controls targeting the captured workspace path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenInAppLaunchState {
    pub phase: LaunchPhase,
    pub path: Option<String>,
}

/// `OpenInAppLaunchState.phase` (`'idle' | 'busy' | 'error'`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LaunchPhase {
    Idle,
    Busy,
    Error,
}

impl LaunchPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Busy => "busy",
            Self::Error => "error",
        }
    }
}

/// Response of one JSON GET: `Ok(None)` is a non-OK reply, `Err` an unreadable
/// reply or unreachable Host.
pub type GetJson = Result<Option<serde_json::Value>, ()>;

/// CROSS-LANE FACADE: the oracle's `fetch` carrier. The native HTTP stack is
/// owned by the connection lanes; integrators bind this to the app HTTP
/// client. Method and header semantics are fixed: GET with
/// `accept: application/json`, POST with `content-type: application/json`.
pub trait OpenInAppFetch {
    /// GET one document-relative route; resolve the parsed body of an OK reply.
    fn get_json(&self, route: &str) -> LocalBoxFuture<'static, GetJson>;
    /// POST one JSON body; resolve `Ok` only for an OK reply.
    fn post_json(
        &self,
        route: &str,
        body: serde_json::Value,
    ) -> LocalBoxFuture<'static, Result<(), ()>>;
}

/// Page-lifetime availability, persisted last choice, and the launch carrier
/// shared by Session menus and directory controls.
///
/// Availability and choice publish through snapshot stores so observers share
/// the same catalog and choice. `choice` mirrors the web client's
/// `dsh.open-in-app.choice` persisted store; persistence is the integrator's
/// binding (see [`OpenInAppController::set_choice_persister`]).
pub struct OpenInAppController {
    /// Installed app ids in host menu order; `None` until the host answered.
    pub apps: SnapshotStore<Option<Rc<Vec<String>>>>,
    /// Last chosen app id, or empty before the first choice.
    pub choice: SnapshotStore<String>,
    /// Current launch, shared by pointer and keyboard gestures.
    pub operation: SnapshotStore<OpenInAppLaunchState>,
    fetcher: Rc<dyn OpenInAppFetch>,
    persister: RefCell<Option<Box<dyn Fn(&str)>>>,
}

impl OpenInAppController {
    pub fn new(fetcher: Rc<dyn OpenInAppFetch>) -> Rc<Self> {
        Rc::new(Self {
            apps: SnapshotStore::new(None),
            choice: SnapshotStore::new(String::new()),
            operation: SnapshotStore::new(OpenInAppLaunchState {
                phase: LaunchPhase::Idle,
                path: None,
            }),
            fetcher,
            persister: RefCell::new(None),
        })
    }

    /// Bind the `dsh.open-in-app.choice` persistence write. Reads are seeded
    /// through [`OpenInAppController::restore_choice`].
    pub fn set_choice_persister(&self, persister: Box<dyn Fn(&str)>) {
        *self.persister.borrow_mut() = Some(persister);
    }

    /// Seed the remembered choice read back from the persisted store.
    pub fn restore_choice(&self, choice: String) {
        self.choice.set(choice);
    }

    /// Resolve the remembered nameable installed application, with the button's
    /// first-app fallback. `None` while unavailable.
    pub fn current_app(&self) -> Option<String> {
        let installed = self.apps.get();
        let apps: Vec<&String> = installed
            .as_deref()
            .map(|apps| {
                apps.iter()
                    .filter(|id| app_label_key(id).is_some())
                    .collect()
            })
            .unwrap_or_default();
        let choice = self.choice.get();
        if apps.iter().any(|id| id.as_str() == choice) {
            return Some(choice);
        }
        apps.first().map(|id| (*id).clone())
    }

    /// Read availability once per controller life. A failed read publishes an
    /// empty list, which renders no button at all.
    pub async fn load(self: &Rc<Self>) {
        let mut apps: Vec<String> = Vec::new();
        if let Ok(Some(payload)) = (self.fetcher.get_json(routes::APPS_ROUTE)).await {
            if let Some(list) = payload.get("apps").and_then(|v| v.as_array()) {
                apps = list
                    .iter()
                    .filter_map(|id| id.as_str().map(str::to_owned))
                    .collect();
            }
        }
        // An unreachable Host or an unreadable reply supplies no directory
        // openers in menus or controls.
        self.apps.set(Some(Rc::new(apps)));
    }

    /// Remember one picked app id; ignored while a launch holds the operation.
    pub fn choose(&self, app_id: &str) {
        if self.operation.get().phase != LaunchPhase::Busy {
            self.choice.set(app_id.to_string());
            if let Some(persist) = self.persister.borrow().as_ref() {
                persist(app_id);
            }
        }
    }

    /// Launch one installed app on a workspace directory.
    ///
    /// Concurrent gestures are ignored until the current Host request settles.
    /// Host and transport failures resolve without rejecting: refusal and
    /// transport failure share the same user-visible outcome.
    pub async fn launch(&self, app_id: &str, path: &str) -> OpenInAppOutcome {
        if self.operation.get().phase == LaunchPhase::Busy {
            return OpenInAppOutcome::Skipped;
        }
        self.operation.set(OpenInAppLaunchState {
            phase: LaunchPhase::Busy,
            path: Some(path.to_string()),
        });
        let body = serde_json::json!({ "app": app_id, "path": path });
        let outcome = match (self.fetcher.post_json(routes::OPEN_ROUTE, body)).await {
            Ok(()) => {
                self.operation.set(OpenInAppLaunchState {
                    phase: LaunchPhase::Idle,
                    path: Some(path.to_string()),
                });
                OpenInAppOutcome::Opened
            }
            Err(()) => {
                self.operation.set(OpenInAppLaunchState {
                    phase: LaunchPhase::Error,
                    path: Some(path.to_string()),
                });
                OpenInAppOutcome::Failed(OpenInAppPathFailure::OpenError)
            }
        };
        outcome
    }
}
