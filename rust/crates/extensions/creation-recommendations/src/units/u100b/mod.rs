//! Human-authorized creation, installation and recovery of personalized pages.

mod bundle;
pub mod prompt;
#[cfg(test)]
mod tests;
pub use bundle::{NativeEntries, RESERVED_PREFIX, ValidatedBundle, validate};
use bundle::{copy, private_directory, reserved_id};

use dsh_cordis::{BoxFuture, BoxedEffect, Context, Plugin};
use dsh_extensions_plugin_recommendations::units::u102a::{
    ActionResult, Application, CardId, Cards, Catalog, ChangeResult, LiveRoot, Proposal,
};
use dsh_prelude::{
    anyhow::{Result, ensure},
    async_trait,
    serde_json::{self, Value},
    tokio::{
        self,
        sync::{RwLock, watch},
    },
    tracing,
    uuid::Uuid,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

pub const ACTION: &str = "create_personalized_page";
pub const SERVICE: &str = "creationRecommendations";
pub const OPEN_PHASES: &[&str] = &["cancelled", "failed", "interrupted", "unconfirmed"];
pub const STATUS_FIELDS: &[&str] = &["slot", "customLocation", "application"];
pub const STATUS_GUIDANCE: &str = "Cancelled means a started background creation was stopped before installation. Cancelled, failed or interrupted runs can be retried from their existing card; no new proposal is needed. A removed page can be restored from its card while its files remain; if they are gone, a new proposal is needed.";
pub const SKILL_DESCRIPTION: &str = "Plan an optional page or small tool when the user asks for a page, tab, panel, tool or interface in this app (even for one-off use), wants something to keep, revisit or update later, will keep changing data in your answer, or wants a live view of this app’s own data (Sessions, tasks, logs, workspace). Load this before reading any files or source; it says how to submit the proposal. Not for requested files or code, ordinary answers, existing-feature questions, quoted wishes or declined offers.";
const POLICY: &str = include_str!(
    "../../../../../../../packages/extensions/creation-recommendations/skills/personalized-pages.md"
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Slot {
    SidebarRight,
    Page,
    SidebarLeft,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub slot: Slot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_location: Option<String>,
}

impl Location {
    fn from_json(value: &Value) -> Option<Self> {
        let slot = serde_json::from_value(value.get("slot")?.clone()).ok()?;
        let custom_location = match value.get("customLocation") {
            None => None,
            Some(text) => Some(valid_placement(text)?),
        };
        Some(Self {
            slot,
            custom_location,
        })
    }
}

fn valid_placement(value: &Value) -> Option<String> {
    let value = value.as_str()?.trim();
    (!value.is_empty() && value.encode_utf16().count() <= 1000).then(|| value.to_owned())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Details {
    slot: Slot,
    initial_content: Option<String>,
}

fn details(proposal: &Proposal) -> Option<Details> {
    if proposal.action != ACTION {
        return None;
    }
    serde_json::from_value(proposal.details.clone()).ok()
}

pub fn dismissal(proposal: &Proposal, payload: Option<&Value>) -> Option<Location> {
    let details = details(proposal)?;
    let slot = payload
        .and_then(|payload| serde_json::from_value(payload.get("slot")?.clone()).ok())
        .unwrap_or(details.slot);
    let custom_location =
        payload.and_then(|payload| valid_placement(payload.get("customLocation")?));
    Some(Location {
        slot,
        custom_location,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Create,
    Undo,
    Cancel,
    Restore,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Phase {
    Creating,
    Installing,
    Cancelled,
    Installed,
    Kept,
    Removed,
    Failed,
    Interrupted,
    Unconfirmed,
    Dismissed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Data {
    #[serde(flatten)]
    location: Location,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bundle_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    application: Option<Application>,
}

#[derive(Clone)]
struct Card {
    id: CardId,
    phase: Phase,
    data: Data,
}

impl Card {
    fn read(
        decision: dsh_extensions_plugin_recommendations::units::u102a::Decision,
    ) -> Option<Self> {
        if decision.action != ACTION {
            return None;
        }
        let mut data: Data = serde_json::from_value(decision.data?).ok()?;
        if let Some(text) = data.location.custom_location.take() {
            data.location.custom_location = Some(valid_placement(&Value::String(text))?);
        }
        let phase = serde_json::from_value(Value::String(decision.phase)).ok()?;
        Some(Self {
            id: decision.card_id,
            phase,
            data,
        })
    }

    fn decision(&self) -> Result<dsh_extensions_plugin_recommendations::units::u102a::Decision> {
        Ok(
            dsh_extensions_plugin_recommendations::units::u102a::Decision {
                card_id: self.id.clone(),
                action: ACTION.into(),
                phase: serde_json::from_value(serde_json::to_value(self.phase)?)?,
                data: Some(serde_json::to_value(&self.data)?),
            },
        )
    }
}

pub trait PageCards: Cards {
    fn decisions(
        &self,
        root: &LiveRoot,
    ) -> Vec<dsh_extensions_plugin_recommendations::units::u102a::Decision>;
    fn roots(&self) -> Vec<LiveRoot>;
    fn working_directory(&self, root: &LiveRoot) -> Option<PathBuf>;
}

pub trait PageManager: Catalog {
    /// Enqueue the owned profile change before returning its receipt.
    fn install(&self, bundle: ValidatedBundle) -> Result<BoxFuture<'static, Result<ChangeResult>>>;
    fn remove(&self, bundle: &str) -> Result<BoxFuture<'static, Result<ChangeResult>>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Cancelled,
    Interrupted,
}

pub struct CreateRequest {
    pub child_id: Uuid,
    pub parent: LiveRoot,
    pub title: String,
    pub brief: String,
    pub initial_content: Option<String>,
    pub location: Location,
    pub directory: PathBuf,
    pub package_name: String,
}

/// A provider runs the Creator in its reserved source directory with the
/// user's accepted brief and placement. It waits for teardown on cancellation.
#[async_trait]
pub trait Creator: Send + Sync {
    async fn create(
        &self,
        request: CreateRequest,
        stop: watch::Receiver<Option<Stop>>,
    ) -> Result<bool>;
    /// Inspect the live subagent ancestry to enforce the manager write guard.
    fn under_creator(&self, agent: &str, creator: Uuid) -> bool;
}

pub trait Registrations: Send + Sync {
    fn skill(&self, service: Arc<PersonalizedPages>) -> Result<BoxedEffect>;
    fn cards_and_lifecycle(&self, service: Arc<PersonalizedPages>) -> Result<BoxedEffect>;
}

struct Job {
    parent: LiveRoot,
    child_id: Uuid,
    stop: watch::Sender<Option<Stop>>,
    done: watch::Receiver<bool>,
    installing: bool,
}

type Key = (String, CardId);

#[derive(Clone, Debug)]
pub struct Directories {
    pub profile: PathBuf,
    pub fallback_cwd: PathBuf,
}

pub struct PersonalizedPages {
    cards: Arc<dyn PageCards>,
    manager: Arc<dyn PageManager>,
    creator: Arc<dyn Creator>,
    native: Arc<dyn NativeEntries>,
    directories: Directories,
    jobs: Mutex<HashMap<Key, Job>>,
    operations: RwLock<()>,
    stopped: watch::Sender<bool>,
}

#[derive(Debug, thiserror::Error)]
enum CreationError {
    #[error("The Creator did not finish the plugin.")]
    Incomplete,
    #[error("The reserved package name is already in use.")]
    Exists,
    #[error("Page creation was stopped.")]
    Stopped,
}

impl PersonalizedPages {
    pub fn new(
        cards: Arc<dyn PageCards>,
        manager: Arc<dyn PageManager>,
        creator: Arc<dyn Creator>,
        native: Arc<dyn NativeEntries>,
        directories: Directories,
    ) -> Self {
        Self {
            cards,
            manager,
            creator,
            native,
            directories,
            jobs: Mutex::new(HashMap::new()),
            operations: RwLock::new(()),
            stopped: watch::Sender::new(false),
        }
    }

    pub async fn load_skill(&self) -> Result<String> {
        let entries: Vec<_> = self
            .manager
            .list_bundles()
            .await?
            .iter()
            .filter(|bundle| bundle.official)
            .map(|bundle| bundle.english_catalog_entry())
            .collect();
        Ok(format!(
            "{POLICY}\n## Existing capabilities to check against this page plan\n\n{}",
            serde_json::to_string(&entries)?
        ))
    }

    pub async fn recover(&self, root: &LiveRoot) -> Result<()> {
        let _operation = self.operations.read().await;
        if self.refusal(root).is_some() {
            return Ok(());
        }
        self.recover_current(root).await
    }

    async fn recover_current(&self, root: &LiveRoot) -> Result<()> {
        let pending = self.recoverable(root);
        if pending.is_empty() {
            return Ok(());
        }
        let bundles = self.manager.list_bundles().await?;
        if self.refusal(root).is_some() {
            return Ok(());
        }
        for mut card in pending {
            if let Some(bundle) = bundles.iter().find(|bundle| {
                bundle.installed && Some(bundle.name.as_str()) == card.data.bundle_name.as_deref()
            }) {
                card.phase = Phase::Installed;
                card.data.application =
                    (bundle.error || !bundle.enabled).then_some(Application::Failed);
            } else if matches!(
                card.phase,
                Phase::Creating | Phase::Installing | Phase::Unconfirmed
            ) {
                card.phase = Phase::Interrupted;
            } else {
                continue;
            }
            self.record(root, &card)?;
        }
        Ok(())
    }

    pub async fn root_opened(&self, root: &LiveRoot) -> Result<()> {
        let _operation = self.operations.read().await;
        if self.refusal(root).is_some() {
            return Ok(());
        }
        if let Err(error) = self.recover_current(root).await {
            tracing::warn!(session = %root.session_id, %error, "cannot confirm created plugins");
            for mut card in self.recoverable(root) {
                if card.phase != Phase::Unconfirmed {
                    card.phase = Phase::Unconfirmed;
                    self.record(root, &card)?;
                }
            }
        }
        Ok(())
    }

    pub fn root_disposed(&self, root: &LiveRoot) -> Result<()> {
        let jobs = self.jobs.lock().expect("creation jobs");
        for ((_, id), job) in jobs
            .iter()
            .filter(|(_, job)| job.parent == *root && !job.installing)
        {
            stop_job(job, Stop::Interrupted);
            if let Some(mut card) = self.cards.decision(root, id).and_then(Card::read) {
                card.phase = Phase::Interrupted;
                self.record(root, &card)?;
            }
        }
        Ok(())
    }

    pub fn permits_tool(&self, agent: &str, name: &str, arguments: &Value) -> bool {
        if name != "plugin_manager"
            || matches!(
                arguments.get("action").and_then(Value::as_str),
                Some("list_plugins" | "list_bundles" | "list_version_exemptions")
            )
        {
            return true;
        }
        let creators: Vec<_> = self
            .jobs
            .lock()
            .expect("creation jobs")
            .values()
            .map(|job| (job.parent.clone(), job.child_id))
            .collect();
        !creators.into_iter().any(|(parent, child)| {
            self.cards.current_root(&parent.session_id) == Some(parent)
                && self.creator.under_creator(agent, child)
        })
    }

    pub async fn act(
        self: &Arc<Self>,
        root: &LiveRoot,
        id: &CardId,
        verb: Verb,
        payload: Option<&Value>,
    ) -> Result<ActionResult> {
        let location = payload.and_then(Location::from_json);
        if verb == Verb::Create && location.is_none() {
            return Ok(refused("invalid-location"));
        }
        let _operation = self.operations.read().await;
        if let Some(reason) = self.refusal(root) {
            return Ok(refused(reason));
        }
        let Some(proposal) = self.cards.proposal(root, id) else {
            return Ok(refused("unknown"));
        };
        let Some(details) = details(&proposal) else {
            return Ok(refused("unknown"));
        };
        let key = (root.session_id.clone(), id.clone());
        let active = {
            let jobs = self.jobs.lock().expect("creation jobs");
            jobs.get(&key).map(|job| {
                if verb == Verb::Cancel && !job.installing {
                    stop_job(job, Stop::Cancelled);
                    Some(job.done.clone())
                } else {
                    None
                }
            })
        };
        if let Some(done) = active {
            if let Some(mut done) = done {
                let _ = done.wait_for(|done| *done).await;
            }
            return Ok(ActionResult::Accepted);
        }
        let previous = self.cards.decision(root, id).and_then(Card::read);
        if let Some(card) = previous {
            match card.phase {
                Phase::Installed | Phase::Kept if verb == Verb::Undo => {
                    return self.undo(root, card).await;
                }
                Phase::Removed if verb == Verb::Restore => return self.restore(root, card).await,
                Phase::Installed | Phase::Kept | Phase::Removed | Phase::Dismissed => {
                    return settled(&card);
                }
                _ if verb == Verb::Cancel => return settled(&card),
                _ => {}
            }
        }
        if let (Verb::Create, Some(location)) = (verb, location) {
            self.start(root, key, proposal, details, location)
        } else {
            Ok(refused("unavailable"))
        }
    }

    fn start(
        self: &Arc<Self>,
        root: &LiveRoot,
        key: Key,
        proposal: Proposal,
        details: Details,
        location: Location,
    ) -> Result<ActionResult> {
        let mut jobs = self.jobs.lock().expect("creation jobs");
        if jobs.contains_key(&key) {
            return Ok(ActionResult::Accepted);
        }
        if let Some(reason) = self.refusal(root) {
            return Ok(refused(reason));
        }
        let id = Uuid::new_v4();
        let child_id = Uuid::new_v4();
        let directory = self
            .cards
            .working_directory(root)
            .unwrap_or_else(|| self.directories.fallback_cwd.clone())
            .join(".dsh-created-plugins")
            .join(id.to_string());
        let request = CreateRequest {
            child_id,
            parent: root.clone(),
            title: proposal.title,
            brief: proposal.brief,
            initial_content: details.initial_content,
            location: location.clone(),
            directory,
            package_name: format!("{RESERVED_PREFIX}{id}"),
        };
        let card = Card {
            id: key.1.clone(),
            phase: Phase::Creating,
            data: Data {
                location,
                bundle_name: Some(request.package_name.clone()),
                application: None,
            },
        };
        self.record(root, &card)?;
        let (stop, cancelled) = watch::channel(None);
        let (completion, done) = watch::channel(false);
        jobs.insert(
            key.clone(),
            Job {
                parent: root.clone(),
                child_id,
                stop,
                done,
                installing: false,
            },
        );
        let service = self.clone();
        tokio::spawn(async move {
            let _finish = FinishJob {
                service: service.clone(),
                key: key.clone(),
                completion,
            };
            service.generate(id, request, card, &key, cancelled).await;
        });
        Ok(ActionResult::Accepted)
    }

    async fn generate(
        &self,
        id: Uuid,
        request: CreateRequest,
        mut card: Card,
        key: &Key,
        stop: watch::Receiver<Option<Stop>>,
    ) {
        let name = request.package_name.clone();
        let parent = request.parent.clone();
        let source = request.directory.clone();
        let destination = self.profile_copy(id);
        let outcome: Result<()> = async {
            check_stop(&stop)?;
            tokio::task::spawn_blocking({
                let source = source.clone();
                move || {
                    if let Some(parent) = source.parent() {
                        private_directory(parent, true)?;
                    }
                    private_directory(&source, false)
                }
            })
            .await??;
            check_stop(&stop)?;
            if !self.creator.create(request, stop.clone()).await? {
                return Err(CreationError::Incomplete.into());
            }
            check_stop(&stop)?;
            if self
                .manager
                .list_bundles()
                .await?
                .iter()
                .any(|bundle| bundle.name == name)
            {
                return Err(CreationError::Exists.into());
            }
            let bundle = tokio::task::spawn_blocking({
                let native = self.native.clone();
                move || {
                    let bundle = validate(&source, &name, native.as_ref())?;
                    if let Some(parent) = destination.parent() {
                        private_directory(parent, true)?;
                    }
                    copy(&bundle, &destination, native.as_ref())
                }
            })
            .await??;
            {
                let mut jobs = self.jobs.lock().expect("creation jobs");
                check_stop(&stop)?;
                ensure!(
                    self.refusal(&parent).is_none(),
                    "creation root is unavailable"
                );
                card.phase = Phase::Installing;
                self.record(&parent, &card)?;
                jobs.get_mut(key).expect("owned creation job").installing = true;
            }
            self.install(&parent, &mut card, bundle).await?;
            Ok(())
        }
        .await;
        if let Err(error) = outcome {
            tracing::warn!(%error, "interface creation failed");
            card.phase = match *stop.borrow() {
                Some(Stop::Cancelled) => Phase::Cancelled,
                Some(Stop::Interrupted) => Phase::Interrupted,
                None => Phase::Failed,
            };
            if let Some(root) = self.cards.current_root(&parent.session_id) {
                if let Err(error) = self.record(&root, &card) {
                    tracing::warn!(%error, "recording interface creation failure failed");
                }
            }
        }
    }

    async fn undo(&self, root: &LiveRoot, mut card: Card) -> Result<ActionResult> {
        let Some(name) = valid_bundle(&card) else {
            return Ok(refused("unavailable"));
        };
        let installed = self.installed(name).await?;
        if let Some(reason) = self.refusal(root) {
            return Ok(refused(reason));
        }
        let application = if installed.is_some() {
            let mut stopped = self.stopped.subscribe();
            tokio::select! {
                biased;
                _ = stopped.wait_for(|stop| *stop) => return Ok(unconfirmed()),
                result = async { self.manager.remove(name)?.await } => result?.application,
            }
        } else {
            Application::Applied
        };
        if application == Application::Applied {
            card.phase = Phase::Removed;
        }
        card.data.application = Some(application);
        self.record(root, &card)?;
        settled(&card)
    }

    async fn restore(&self, root: &LiveRoot, mut card: Card) -> Result<ActionResult> {
        let Some(name) = valid_bundle(&card).map(str::to_owned) else {
            return Ok(refused("unavailable"));
        };
        let directory = self.profile_copy(reserved_id(&name).expect("reserved name"));
        let native = self.native.clone();
        let validation =
            tokio::task::spawn_blocking(move || validate(&directory, &name, native.as_ref()))
                .await?;
        let bundle = match validation {
            Ok(bundle) => bundle,
            Err(error) => {
                tracing::warn!(%error, "cannot restore retained interface");
                return Ok(refused("source-missing"));
            }
        };
        let installed = self.installed(bundle.name()).await?;
        if let Some(reason) = self.refusal(root) {
            return Ok(refused(reason));
        }
        card.data.application = None;
        if installed.is_some() {
            card.phase = Phase::Installed;
            self.record(root, &card)?;
            return settled(&card);
        }
        card.phase = Phase::Installing;
        self.record(root, &card)?;
        match self.install(root, &mut card, bundle).await {
            Ok(Some(result)) => Ok(result),
            Ok(None) => Ok(unconfirmed()),
            Err(error) => {
                tracing::warn!(%error, "restoring interface failed");
                if self.refusal(root).is_some() {
                    return Ok(unconfirmed());
                }
                card.phase = Phase::Failed;
                self.record(root, &card)?;
                settled(&card)
            }
        }
    }

    async fn install(
        &self,
        root: &LiveRoot,
        card: &mut Card,
        bundle: ValidatedBundle,
    ) -> Result<Option<ActionResult>> {
        let name = bundle.name().to_owned();
        let mut stopped = self.stopped.subscribe();
        let result = tokio::select! {
            biased;
            _ = stopped.wait_for(|stop| *stop) => return Ok(None),
            result = async { self.manager.install(bundle)?.await } => result?,
        };
        let installed = self.installed(&name).await?;
        if *self.stopped.borrow() {
            return Ok(None);
        }
        let Some(current) = self.cards.current_root(&root.session_id) else {
            return Ok(None);
        };
        card.phase = if installed.is_some() {
            Phase::Installed
        } else {
            Phase::Failed
        };
        card.data.application = Some(result.application);
        self.record(&current, card)?;
        Ok(Some(settled(card)?))
    }

    fn refusal(&self, root: &LiveRoot) -> Option<&'static str> {
        if *self.stopped.borrow() {
            Some("closing")
        } else if self.cards.current_root(&root.session_id).as_ref() != Some(root) {
            Some("not-live-root")
        } else {
            None
        }
    }

    fn recoverable(&self, root: &LiveRoot) -> Vec<Card> {
        let jobs = self.jobs.lock().expect("creation jobs");
        self.cards
            .decisions(root)
            .into_iter()
            .filter_map(Card::read)
            .filter(|card| {
                matches!(
                    card.phase,
                    Phase::Creating
                        | Phase::Installing
                        | Phase::Interrupted
                        | Phase::Cancelled
                        | Phase::Failed
                        | Phase::Unconfirmed
                ) && !jobs.contains_key(&(root.session_id.clone(), card.id.clone()))
            })
            .collect()
    }

    async fn installed(
        &self,
        name: &str,
    ) -> Result<Option<dsh_extensions_plugin_recommendations::units::u102a::Bundle>> {
        Ok(self
            .manager
            .list_bundles()
            .await?
            .into_iter()
            .find(|bundle| bundle.name == name && bundle.installed))
    }

    fn record(&self, root: &LiveRoot, card: &Card) -> Result<()> {
        self.cards.record(root, card.decision()?)
    }

    fn profile_copy(&self, id: Uuid) -> PathBuf {
        self.directories
            .profile
            .join("created-plugins")
            .join(id.to_string())
    }

    pub async fn close(&self) {
        self.stopped.send_replace(true);
        let active: Vec<_> = self
            .jobs
            .lock()
            .expect("creation jobs")
            .values()
            .map(|job| {
                if !job.installing {
                    stop_job(job, Stop::Interrupted);
                }
                job.done.clone()
            })
            .collect();
        let _operations = self.operations.write().await;
        for mut done in active {
            let _ = done.wait_for(|done| *done).await;
        }
    }
}

fn valid_bundle(card: &Card) -> Option<&str> {
    card.data
        .bundle_name
        .as_deref()
        .filter(|name| reserved_id(name).is_some())
}

fn stop_job(job: &Job, reason: Stop) {
    job.stop.send_if_modified(|stop| {
        if stop.is_some() {
            return false;
        }
        *stop = Some(reason);
        true
    });
}

fn check_stop(stop: &watch::Receiver<Option<Stop>>) -> Result<()> {
    if stop.borrow().is_some() {
        return Err(CreationError::Stopped.into());
    }
    Ok(())
}

fn refused(reason: &'static str) -> ActionResult {
    ActionResult::Refused { reason }
}
fn unconfirmed() -> ActionResult {
    ActionResult::Unconfirmed { reason: "closing" }
}
fn settled(card: &Card) -> Result<ActionResult> {
    Ok(ActionResult::Settled {
        decision: card.decision()?,
    })
}

struct FinishJob {
    service: Arc<PersonalizedPages>,
    key: Key,
    completion: watch::Sender<bool>,
}

impl Drop for FinishJob {
    fn drop(&mut self) {
        self.service
            .jobs
            .lock()
            .expect("creation jobs")
            .remove(&self.key);
        self.completion.send_replace(true);
    }
}

pub struct CreationPlugin {
    pub service: Arc<PersonalizedPages>,
    pub registrations: Arc<dyn Registrations>,
}

#[async_trait]
impl Plugin for CreationPlugin {
    fn name(&self) -> &'static str {
        "creation-recommendations"
    }
    async fn apply(&self, ctx: &Context) -> Result<()> {
        let service = self.service.clone();
        ctx.provide(SERVICE, service.clone())?;
        ctx.effect(self.registrations.skill(service.clone())?)?;
        ctx.effect(self.registrations.cards_and_lifecycle(service.clone())?)?;
        ctx.effect({
            let service = service.clone();
            move || async move { service.close().await }
        })?;
        for root in service.cards.roots() {
            service.root_opened(&root).await?;
        }
        Ok(())
    }
}
