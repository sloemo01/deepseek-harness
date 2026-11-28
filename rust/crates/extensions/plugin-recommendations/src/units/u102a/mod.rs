//! Explicit-need recommendations for shipped optional plugins.

use dsh_cordis::{BoxFuture, BoxedEffect, Context, Plugin};
use dsh_prelude::{
    anyhow::Result,
    async_trait,
    serde_json::{self, Value, json},
    tokio::{
        self,
        sync::{RwLock, watch},
    },
    tracing,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

pub const ACTION: &str = "enable_official_plugin";
pub const SERVICE: &str = "pluginRecommendations";
pub const OPEN_PHASES: &[&str] = &["failed", "unconfirmed"];
pub const STATUS_GUIDANCE: &str = "Plugin cards: enabled means the plugin is on now, or after a DSH restart when application is restart-required; already-enabled means it was on before; failed, or unconfirmed when a reload cut enabling off, can be retried from the card; dismissed means the user declined it, so do not offer it again in this conversation; enabling authorizes nothing beyond that plugin.";
pub const SKILL_DESCRIPTION: &str = "Check DSH’s optional plugins when the user asks how to do or use something in this app, whether it can, or says a capability is missing or should change: tools, input, thinking or title display, session search, terminals, worktrees, agent teams, desktop control, automation, access, approvals, badges or signatures, plugins or plugin sources. Not a request to develop DSH, even in its own repository: load before reading files or source. Not for ordinary tasks, quoted wishes or declined offers.";

const POLICY: &str = include_str!(
    "../../../../../../../packages/extensions/plugin-recommendations/skills/official-plugins.md"
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LocalizedText {
    Plain(String),
    Translations {
        en: String,
        #[serde(flatten)]
        additional: BTreeMap<String, String>,
    },
}

impl LocalizedText {
    pub fn english(&self) -> &str {
        match self {
            Self::Plain(text) | Self::Translations { en: text, .. } => text,
        }
    }
}

#[derive(Clone)]
pub struct Bundle {
    pub name: String,
    pub title: Option<LocalizedText>,
    pub description: Option<LocalizedText>,
    pub fallback_description: Option<String>,
    pub official: bool,
    pub optional: bool,
    pub missing: bool,
    pub read_only: bool,
    pub error: bool,
    pub enabled: bool,
    pub installed: bool,
}

impl Bundle {
    pub fn eligible(&self) -> bool {
        self.official && self.optional && !self.missing && !self.read_only && !self.error
    }

    pub fn text(&self) -> (LocalizedText, LocalizedText) {
        (
            self.title
                .clone()
                .unwrap_or_else(|| LocalizedText::Plain(self.name.clone())),
            self.description.clone().unwrap_or_else(|| {
                LocalizedText::Plain(self.fallback_description.clone().unwrap_or_default())
            }),
        )
    }

    pub fn english_catalog_entry(&self) -> Value {
        let (title, description) = self.text();
        json!({
            "name": self.name, "title": title.english(),
            "description": description.english(), "enabled": self.enabled,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Application {
    Applied,
    RestartRequired,
    Overridden,
    Failed,
    Cancelled,
}

pub struct ChangeResult {
    pub application: Application,
    pub error_code: Option<String>,
}

#[async_trait]
pub trait Catalog: Send + Sync {
    async fn list_bundles(&self) -> Result<Vec<Bundle>>;
}

#[async_trait]
pub trait PluginManager: Catalog {
    /// Enqueue the change in the profile owner before giving back a receipt.
    /// Dropping the receipt ends the wait while the committed operation continues.
    fn enable(&self, bundle: &str) -> Result<BoxFuture<'static, Result<ChangeResult>>>;
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LiveRoot {
    pub session_id: String,
    pub generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CardId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub card_id: CardId,
    pub action: String,
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum ActionResult {
    Accepted,
    Settled { decision: Decision },
    Refused { reason: &'static str },
    Unconfirmed { reason: &'static str },
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum Description {
    Available {
        title: LocalizedText,
        description: LocalizedText,
        enabled: bool,
    },
    Refused {
        reason: &'static str,
    },
}

pub struct Proposal {
    pub action: String,
    pub title: String,
    pub brief: String,
    pub details: Value,
}

/// The action-card owner serializes clicks and owns authorization and the log.
/// A generation represents the exact live root, including after a reopen.
pub trait Cards: Send + Sync {
    fn current_root(&self, session_id: &str) -> Option<LiveRoot>;
    fn proposal(&self, root: &LiveRoot, id: &CardId) -> Option<Proposal>;
    fn decision(&self, root: &LiveRoot, id: &CardId) -> Option<Decision>;
    fn record(&self, root: &LiveRoot, decision: Decision) -> Result<()>;
}

pub trait Registrations: Send + Sync {
    /// Register the `enable` global verb, open phases, schema, and reconciliation handler.
    fn card(&self, service: Arc<Recommendations>) -> Result<BoxedEffect>;
    /// Register the gated `official-plugins` bundled, model-only skill at rank 600.
    fn skill(&self, service: Arc<Recommendations>) -> Result<BoxedEffect>;
}

pub struct Recommendations {
    manager: Arc<dyn PluginManager>,
    cards: Arc<dyn Cards>,
    in_flight: RwLock<()>,
    stopped: watch::Sender<bool>,
}

impl Recommendations {
    pub fn new(manager: Arc<dyn PluginManager>, cards: Arc<dyn Cards>) -> Self {
        Self {
            manager,
            cards,
            in_flight: RwLock::new(()),
            stopped: watch::Sender::new(false),
        }
    }

    pub async fn load_skill(&self) -> Result<String> {
        let bundles = self.manager.list_bundles().await?;
        let entries: Vec<_> = bundles
            .iter()
            .filter(|bundle| bundle.eligible())
            .map(Bundle::english_catalog_entry)
            .collect();
        Ok(format!(
            "{POLICY}\n## Official plugins\n\n{}",
            serde_json::to_string(&entries)?
        ))
    }

    pub async fn describe(&self, root: &LiveRoot, id: &CardId) -> Result<Description> {
        if let Some(reason) = self.refusal(root) {
            return Ok(Description::Refused { reason });
        }
        let Some(name) = self.bundle_name(root, id) else {
            return Ok(Description::Refused { reason: "unknown" });
        };
        let Some(bundle) = self.find_bundle(&name).await?.filter(Bundle::eligible) else {
            return Ok(Description::Refused {
                reason: "unavailable",
            });
        };
        let (title, description) = bundle.text();
        Ok(Description::Available {
            title,
            description,
            enabled: bundle.enabled,
        })
    }

    /// Like the source `confirm`, reconciliation records even while closing:
    /// an interrupted enable that landed must not stay `unconfirmed`.
    pub async fn reconcile(&self, root: &LiveRoot, id: &CardId) -> Result<()> {
        let _operation = self.in_flight.read().await;
        let Some(name) = self.bundle_name(root, id) else {
            return Ok(());
        };
        let unconfirmed = self
            .cards
            .decision(root, id)
            .is_some_and(|decision| decision.phase == "unconfirmed");
        if unconfirmed
            && self
                .find_bundle(&name)
                .await?
                .is_some_and(|bundle| bundle.enabled)
        {
            self.record(root, id, "enabled", None)?;
        }
        Ok(())
    }

    /// The source checks a settled decision and catalog eligibility before the
    /// closing and live-root refusals, so a settled card settles unchanged and
    /// an unavailable plugin refuses `unavailable` even while closing.
    pub async fn enable(&self, root: &LiveRoot, id: &CardId) -> Result<ActionResult> {
        let _operation = self.in_flight.read().await;
        let Some(name) = self.bundle_name(root, id) else {
            return Ok(ActionResult::Refused { reason: "unknown" });
        };
        let previous = self.cards.decision(root, id);
        if let Some(decision) = previous
            .as_ref()
            .filter(|decision| !OPEN_PHASES.contains(&decision.phase.as_str()))
        {
            return Ok(ActionResult::Settled {
                decision: decision.clone(),
            });
        }
        let Some(bundle) = self.find_bundle(&name).await?.filter(Bundle::eligible) else {
            return Ok(ActionResult::Refused {
                reason: "unavailable",
            });
        };
        if let Some(reason) = self.refusal(root) {
            return Ok(ActionResult::Refused { reason });
        }
        if bundle.enabled {
            let continued = previous.is_some_and(|decision| decision.phase == "unconfirmed");
            return self.record(
                root,
                id,
                if continued {
                    "enabled"
                } else {
                    "already-enabled"
                },
                None,
            );
        }
        let accepted = match self.manager.enable(&bundle.name) {
            Ok(accepted) => accepted,
            Err(error) => {
                tracing::warn!(plugin = %bundle.name, %error, "plugin enabling was rejected");
                return self.record(
                    root,
                    id,
                    "failed",
                    Some(json!({"errorCode": "operation-error"})),
                );
            }
        };
        let mut stopped = self.stopped.subscribe();
        let result = tokio::select! {
            biased;
            _ = stopped.wait_for(|stopped| *stopped) => {
                self.record(root, id, "unconfirmed", None)?;
                return Ok(ActionResult::Unconfirmed { reason: "closing" });
            }
            result = accepted => result,
        };
        match result {
            Err(error) => {
                tracing::warn!(plugin = %bundle.name, %error, "plugin enabling was rejected");
                self.record(
                    root,
                    id,
                    "failed",
                    Some(json!({"errorCode": "operation-error"})),
                )
            }
            Ok(result) => {
                let phase = if result.application == Application::Failed {
                    "failed"
                } else {
                    "enabled"
                };
                let mut data = serde_json::Map::new();
                if result.application == Application::RestartRequired {
                    data.insert("application".into(), json!(Application::RestartRequired));
                }
                if let Some(code) = result.error_code {
                    data.insert("errorCode".into(), Value::String(code));
                }
                self.record(
                    root,
                    id,
                    phase,
                    (!data.is_empty()).then_some(Value::Object(data)),
                )
            }
        }
    }

    async fn find_bundle(&self, name: &str) -> Result<Option<Bundle>> {
        Ok(self
            .manager
            .list_bundles()
            .await?
            .into_iter()
            .find(|bundle| bundle.name == name))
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

    fn bundle_name(&self, root: &LiveRoot, id: &CardId) -> Option<String> {
        let proposal = self.cards.proposal(root, id)?;
        if proposal.action != ACTION {
            return None;
        }
        let name = proposal.details.get("name")?.as_str()?.trim();
        (!name.is_empty()).then(|| name.to_owned())
    }

    fn record(
        &self,
        root: &LiveRoot,
        id: &CardId,
        phase: &str,
        data: Option<Value>,
    ) -> Result<ActionResult> {
        let decision = Decision {
            card_id: id.clone(),
            action: ACTION.into(),
            phase: phase.into(),
            data,
        };
        self.cards.record(root, decision.clone())?;
        Ok(ActionResult::Settled { decision })
    }

    pub async fn close(&self) {
        self.stopped.send_replace(true);
        let _drained = self.in_flight.write().await;
    }
}

pub struct RecommendationPlugin {
    pub manager: Arc<dyn PluginManager>,
    pub cards: Arc<dyn Cards>,
    pub registrations: Arc<dyn Registrations>,
}

#[async_trait]
impl Plugin for RecommendationPlugin {
    fn name(&self) -> &'static str {
        "plugin-recommendations"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        let service = Arc::new(Recommendations::new(
            self.manager.clone(),
            self.cards.clone(),
        ));
        ctx.provide(SERVICE, service.clone())?;
        ctx.effect(self.registrations.skill(service.clone())?)?;
        ctx.effect(self.registrations.card(service.clone())?)?;
        ctx.effect(move || async move { service.close().await })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{future::pending, sync::Mutex};
    use tokio::sync::oneshot;

    struct Manager {
        bundle: Mutex<Bundle>,
        reservation: Mutex<Option<oneshot::Sender<()>>>,
    }

    #[async_trait]
    impl Catalog for Manager {
        async fn list_bundles(&self) -> Result<Vec<Bundle>> {
            Ok(vec![self.bundle.lock().unwrap().clone()])
        }
    }

    impl PluginManager for Manager {
        fn enable(&self, bundle: &str) -> Result<BoxFuture<'static, Result<ChangeResult>>> {
            assert_eq!(bundle, "official/test");
            self.reservation
                .lock()
                .unwrap()
                .take()
                .unwrap()
                .send(())
                .unwrap();
            Ok(Box::pin(pending()))
        }
    }

    struct CardsInMemory {
        root: LiveRoot,
        decision: Mutex<Option<Decision>>,
    }

    impl Cards for CardsInMemory {
        fn current_root(&self, session_id: &str) -> Option<LiveRoot> {
            (session_id == self.root.session_id).then(|| self.root.clone())
        }
        fn proposal(&self, _: &LiveRoot, id: &CardId) -> Option<Proposal> {
            (id.0 == "card").then(|| Proposal {
                action: ACTION.into(),
                title: "Test".into(),
                brief: "Use test".into(),
                details: json!({"name": "official/test"}),
            })
        }
        fn decision(&self, _: &LiveRoot, _: &CardId) -> Option<Decision> {
            self.decision.lock().unwrap().clone()
        }
        fn record(&self, _: &LiveRoot, decision: Decision) -> Result<()> {
            *self.decision.lock().unwrap() = Some(decision);
            Ok(())
        }
    }

    #[tokio::test]
    async fn an_accepted_enable_reconciles_after_the_consumer_unloads() {
        let root = LiveRoot {
            session_id: "root".into(),
            generation: 1,
        };
        let id = CardId("card".into());
        let (accepted, started) = oneshot::channel();
        let manager = Arc::new(Manager {
            bundle: Mutex::new(Bundle {
                name: "official/test".into(),
                title: None,
                description: None,
                fallback_description: None,
                official: true,
                optional: true,
                missing: false,
                read_only: false,
                error: false,
                enabled: false,
                installed: true,
            }),
            reservation: Mutex::new(Some(accepted)),
        });
        let cards = Arc::new(CardsInMemory {
            root: root.clone(),
            decision: Mutex::new(None),
        });
        let service = Recommendations::new(manager.clone(), cards.clone());
        let enable = service.enable(&root, &id);
        let unload = async {
            started.await.unwrap();
            service.close().await;
        };
        let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(enable, unload)
        })
        .await
        .unwrap();
        assert!(matches!(
            result.unwrap(),
            ActionResult::Unconfirmed { reason: "closing" }
        ));
        assert_eq!(cards.decision(&root, &id).unwrap().phase, "unconfirmed");
        manager.bundle.lock().unwrap().enabled = true;
        Recommendations::new(manager, cards.clone())
            .reconcile(&root, &id)
            .await
            .unwrap();
        assert_eq!(cards.decision(&root, &id).unwrap().phase, "enabled");
    }
}
