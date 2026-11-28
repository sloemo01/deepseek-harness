//! Creator action-card placement and command selection.

mod copy;
mod info_store;
mod view;

pub use info_store::{
    CreationInfoStore, CreationInfoSubscription, Observer, PreferenceStorage,
    create_creation_info_store,
};
pub use view::{CreatorCard, CreatorDetails, Preference};

use dsh_prelude::serde_json::{Map, Value};
use dsh_ui_prelude::gpui::AppContext;

pub const ACTION: &str = "create_personalized_page";
pub const LOCALE: &str = "creationRecommendations";
pub const INFO_DISMISSED_KEY: &str = "dsh.creation-recommendations.info-dismissed";
pub const CUSTOM_MAX_UTF16: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    RightSidebar,
    Page,
    LeftSidebar,
}

impl Slot {
    pub fn wire(self) -> &'static str {
        match self {
            Self::RightSidebar => "sidebar-right",
            Self::Page => "page",
            Self::LeftSidebar => "sidebar-left",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "sidebar-right" => Some(Self::RightSidebar),
            "page" => Some(Self::Page),
            "sidebar-left" => Some(Self::LeftSidebar),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
    Slot(Slot),
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Dismissed,
    Creating,
    Installing,
    Cancelled,
    Installed,
    Kept,
    Removed,
    Failed,
    Interrupted,
    Unconfirmed,
}

impl Phase {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Dismissed => "dismissed",
            Self::Creating => "creating",
            Self::Installing => "installing",
            Self::Cancelled => "cancelled",
            Self::Installed => "installed",
            Self::Kept => "kept",
            Self::Removed => "removed",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
            Self::Unconfirmed => "unconfirmed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "dismissed" => Some(Self::Dismissed),
            "creating" => Some(Self::Creating),
            "installing" => Some(Self::Installing),
            "cancelled" => Some(Self::Cancelled),
            "installed" => Some(Self::Installed),
            "kept" => Some(Self::Kept),
            "removed" => Some(Self::Removed),
            "failed" => Some(Self::Failed),
            "interrupted" => Some(Self::Interrupted),
            "unconfirmed" => Some(Self::Unconfirmed),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Application {
    Applied,
    RestartRequired,
    Overridden,
    Failed,
    Cancelled,
}

impl Application {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "applied" => Some(Self::Applied),
            "restart-required" => Some(Self::RestartRequired),
            "overridden" => Some(Self::Overridden),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub fn status_key(self) -> Option<&'static str> {
        match self {
            Self::Applied => None,
            Self::RestartRequired => Some("restart-required"),
            Self::Overridden => Some("overridden"),
            Self::Failed => Some("applicationFailed"),
            Self::Cancelled => Some("applicationCancelled"),
        }
    }
}

/// Validated proposal details. Unknown JSON properties are ignored, as they are
/// by the source zod object schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageDetails {
    pub slot: Slot,
    pub initial_content: Option<String>,
}

/// Validated recorded receipt. A malformed optional property invalidates the
/// whole object, matching the source schema rather than serde's null coercion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageData {
    pub slot: Slot,
    pub custom_location: Option<String>,
    pub bundle_name: Option<String>,
    pub application: Option<Application>,
}

fn optional_string<'a>(object: &'a Map<String, Value>, key: &str) -> Option<Option<&'a str>> {
    match object.get(key) {
        None => Some(None),
        Some(Value::String(value)) => Some(Some(value.as_str())),
        Some(_) => None,
    }
}

pub fn parse_details(value: &Value) -> Option<PageDetails> {
    let object = value.as_object()?;
    let slot = Slot::parse(object.get("slot")?.as_str()?)?;
    let initial_content = optional_string(object, "initialContent")?.map(str::to_owned);
    Some(PageDetails {
        slot,
        initial_content,
    })
}

pub fn parse_data(value: &Value) -> Option<PageData> {
    let object = value.as_object()?;
    let slot = Slot::parse(object.get("slot")?.as_str()?)?;
    let custom_location = optional_string(object, "customLocation")?.map(str::to_owned);
    let bundle_name = optional_string(object, "bundleName")?.map(str::to_owned);
    let application = match object.get("application") {
        None => None,
        Some(Value::String(value)) => Some(Application::parse(value)?),
        Some(_) => return None,
    };
    Some(PageData {
        slot,
        custom_location,
        bundle_name,
        application,
    })
}

/// A persisted decision after the body's phase and data validation. Unknown
/// phases stay present but have no recognized status or recovery action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub phase: Option<Phase>,
    pub data: Option<PageData>,
}

impl Decision {
    pub fn parse(phase: &str, data: Option<&Value>) -> Self {
        Self {
            phase: Phase::parse(phase),
            data: data.and_then(parse_data),
        }
    }

    pub fn projection<'a>(&'a self, proposed_slot: Slot) -> Projection<'a> {
        Projection {
            decision_present: true,
            phase: self.phase,
            proposed_slot,
            data: self.data.as_ref(),
        }
    }
}

pub fn no_decision(proposed_slot: Slot) -> Projection<'static> {
    Projection {
        decision_present: false,
        phase: None,
        proposed_slot,
        data: None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Create,
    Dismiss,
    Cancel,
    Undo,
    Restore,
}

impl Verb {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Dismiss => "dismiss",
            Self::Cancel => "cancel",
            Self::Undo => "undo",
            Self::Restore => "restore",
        }
    }
}

/// Completion of the Host action initiated by one emitted command.
#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    Accepted,
    Settled,
    Refused(String),
    Unconfirmed(String),
    TransportLost,
}

impl Reply {
    pub fn error_key(&self) -> Option<&'static str> {
        match self {
            Self::Accepted | Self::Settled => None,
            Self::TransportLost => Some("transport"),
            Self::Refused(reason) | Self::Unconfirmed(reason) => Some(refusal_key(reason)),
        }
    }
}

pub fn refusal_key(reason: &str) -> &'static str {
    match reason {
        "unknown" => "unknown",
        "access-denied" => "access-denied",
        "not-live-root" => "not-live-root",
        "closing" => "closing",
        "unavailable" => "unavailable",
        "invalid-location" => "invalid-location",
        "read-only" => "read-only",
        "source-missing" => "source-missing",
        _ => "unavailable",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub slot: Slot,
    pub custom_location: Option<String>,
}

impl Placement {
    /// Serialize the exact action payload fields consumed by the Host card route.
    pub fn fields(&self) -> Value {
        let mut fields = Map::new();
        fields.insert("slot".into(), Value::String(self.slot.wire().into()));
        if let Some(custom) = &self.custom_location {
            fields.insert("customLocation".into(), Value::String(custom.clone()));
        }
        Value::Object(fields)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub verb: Verb,
    pub placement: Option<Placement>,
    serial: u64,
}

/// Validated decision projection. `phase` is `None` both without a decision and
/// for an unknown persisted phase; `decision_present` preserves that difference.
pub struct Projection<'a> {
    pub decision_present: bool,
    pub phase: Option<Phase>,
    pub proposed_slot: Slot,
    pub data: Option<&'a PageData>,
}

impl Projection<'_> {
    pub fn offer(&self) -> bool {
        !self.decision_present
            || matches!(
                self.phase,
                Some(Phase::Cancelled | Phase::Failed | Phase::Interrupted | Phase::Unconfirmed)
            )
    }

    pub fn installed(&self) -> bool {
        matches!(self.phase, Some(Phase::Installed | Phase::Kept))
    }

    pub fn applied_slot(&self) -> Option<Slot> {
        self.data.map(|data| data.slot)
    }

    pub fn applied_custom(&self) -> Option<&str> {
        self.data.and_then(|data| data.custom_location.as_deref())
    }
}

#[derive(Default)]
pub struct Form {
    selected: Option<Location>,
    custom: Option<String>,
    info: Option<bool>,
    pending: Option<(u64, Verb)>,
    serial: u64,
    error: Option<&'static str>,
}

impl Form {
    pub fn select(&mut self, location: Location) {
        if self.pending.is_none() {
            self.selected = Some(location);
        }
    }

    pub fn set_custom(&mut self, custom: String) {
        if self.pending.is_none() {
            self.custom = Some(custom);
        }
    }

    pub fn custom(&self) -> Option<&str> {
        self.custom.as_deref()
    }

    pub fn pending(&self) -> Option<Verb> {
        self.pending.map(|(_, verb)| verb)
    }

    pub fn error(&self) -> Option<&'static str> {
        self.error
    }

    pub fn info_open(&self, projection: &Projection<'_>, dismissed: bool) -> bool {
        self.info
            .unwrap_or_else(|| projection.offer() && !dismissed)
    }

    pub fn toggle_info(&mut self, projection: &Projection<'_>, dismissed: &mut bool) {
        let open = self.info_open(projection, *dismissed);
        self.info = Some(!open);
        *dismissed |= open;
    }

    pub fn location(&self, projection: &Projection<'_>) -> Location {
        self.selected.unwrap_or_else(|| {
            projection
                .applied_custom()
                .map_or(Location::Slot(self.slot(projection)), |_| Location::Custom)
        })
    }

    fn slot(&self, projection: &Projection<'_>) -> Slot {
        match self.selected {
            Some(Location::Slot(slot)) => slot,
            _ => projection
                .applied_slot()
                .unwrap_or(projection.proposed_slot),
        }
    }

    pub fn begin(
        &mut self,
        projection: &Projection<'_>,
        verb: Verb,
        info_dismissed: &mut bool,
    ) -> Option<Command> {
        let allowed = match verb {
            Verb::Create | Verb::Dismiss => projection.offer(),
            Verb::Cancel => projection.phase == Some(Phase::Creating),
            Verb::Undo => projection.installed(),
            Verb::Restore => projection.phase == Some(Phase::Removed),
        };
        if !allowed || self.pending.is_some() {
            return None;
        }
        let placement = if matches!(verb, Verb::Create | Verb::Dismiss) {
            let custom_location = if self.location(projection) == Location::Custom {
                let custom = self
                    .custom
                    .as_deref()
                    .or_else(|| projection.applied_custom())
                    .unwrap_or_default()
                    .trim();
                if verb == Verb::Create && custom.is_empty() {
                    return None;
                }
                Some(custom.to_owned())
            } else {
                None
            };
            self.info = Some(false);
            *info_dismissed = true;
            Some(Placement {
                slot: self.slot(projection),
                custom_location,
            })
        } else {
            None
        };
        self.serial += 1;
        self.pending = Some((self.serial, verb));
        self.error = None;
        Some(Command {
            verb,
            placement,
            serial: self.serial,
        })
    }

    pub fn settle(&mut self, command: Command, reply: Reply) -> bool {
        if self.pending != Some((command.serial, command.verb)) {
            return false;
        }
        self.pending = None;
        self.error = reply.error_key();
        true
    }
}

/// Lookup one owned copy row. Unknown keys are absent so the locale service can
/// apply its normal key fallback.
pub fn locale_lookup(locale: dsh_ui_prelude::Locale, key: &str) -> Option<&'static str> {
    let value = copy::message(locale, key);
    (!value.is_empty()).then_some(value)
}

/// Proposal data supplied by the native action-card frame when it instantiates
/// one body. `details` remains JSON here so invalid input can select the
/// frame's fallback instead of being coerced.
pub struct CardRequest {
    pub title: String,
    pub brief: String,
    pub details: Value,
    pub decision: Option<DecisionRequest>,
    pub locale: dsh_ui_prelude::Locale,
}

pub struct DecisionRequest {
    pub phase: String,
    pub data: Option<Value>,
}

pub type BodyFactory = std::rc::Rc<
    dyn Fn(
        CardRequest,
        &mut dsh_ui_prelude::gpui::App,
    ) -> Option<dsh_ui_prelude::gpui::Entity<CreatorCard>>,
>;

/// Create the registrable body factory exactly once for the plugin lifetime.
/// Every invocation creates a separate card/form while sharing the notice store.
pub fn body_factory(info_dismissed: CreationInfoStore) -> BodyFactory {
    std::rc::Rc::new(move |request, cx| {
        let details = parse_details(&request.details)?;
        let initial_content = details.initial_content.clone();
        let entity = cx.new(|entity_cx| {
            CreatorCard::new(
                CreatorDetails {
                    title: request.title.clone(),
                    brief: request.brief.clone(),
                    initial_content,
                },
                details.slot,
                request.locale,
                info_dismissed.clone(),
                entity_cx,
            )
        });
        if let Some(decision) = request.decision {
            let decision = Decision::parse(&decision.phase, decision.data.as_ref());
            entity.update(cx, |card, cx| {
                card.project(decision.projection(details.slot), request.locale, cx)
            });
        }
        Some(entity)
    })
}

/// Registration surface supplied by the native composition owner. Both handles
/// are retained for one plugin lifetime and dropped together on unload.
pub trait Registry {
    type LocaleRegistration;
    type BodyRegistration;

    fn register_locale(
        &mut self,
        namespace: &'static str,
        lookup: fn(dsh_ui_prelude::Locale, &str) -> Option<&'static str>,
    ) -> Self::LocaleRegistration;

    fn register_body(
        &mut self,
        action: &'static str,
        namespace: &'static str,
        body: BodyFactory,
    ) -> Self::BodyRegistration;
}

pub struct Mounted<R: Registry> {
    pub locale: R::LocaleRegistration,
    pub body: R::BodyRegistration,
    pub info_dismissed: CreationInfoStore,
}

/// Mount the browser contribution: shared notice preference, localized copy,
/// and the `create_personalized_page` card body under one lifetime.
pub fn mount<R: Registry>(
    registry: &mut R,
    storage: Option<std::rc::Rc<dyn PreferenceStorage>>,
) -> Mounted<R> {
    let info_dismissed = create_creation_info_store(storage);
    let locale = registry.register_locale(LOCALE, locale_lookup);
    let body = registry.register_body(ACTION, LOCALE, body_factory(info_dismissed.clone()));
    Mounted {
        locale,
        body,
        info_dismissed,
    }
}

/// The Host entry has no runtime contribution; browser registration is the
/// package's client declaration.
pub fn host_apply() {}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn projection<'a>(data: Option<&'a PageData>) -> Projection<'a> {
        Projection {
            decision_present: data.is_some(),
            phase: data.map(|_| Phase::Cancelled),
            proposed_slot: Slot::RightSidebar,
            data,
        }
    }

    #[test]
    fn schemas_validate_whole_objects_without_coercing_null_optional_fields() {
        assert_eq!(
            parse_details(&json!({"slot":"sidebar-right","initialContent":"text","extra":1})),
            Some(PageDetails {
                slot: Slot::RightSidebar,
                initial_content: Some("text".into())
            })
        );
        assert!(parse_details(&json!({"slot":"elsewhere"})).is_none());
        assert!(parse_details(&json!({"slot":"page","initialContent":null})).is_none());
        assert_eq!(
            parse_data(
                &json!({"slot":"page","customLocation":"near chat","bundleName":"x","application":"overridden"})
            ),
            Some(PageData {
                slot: Slot::Page,
                custom_location: Some("near chat".into()),
                bundle_name: Some("x".into()),
                application: Some(Application::Overridden)
            })
        );
        assert!(parse_data(&json!({"slot":"page","customLocation":null})).is_none());
        assert!(parse_data(&json!({"slot":"page","application":"applied-later"})).is_none());
    }

    #[test]
    fn an_unknown_persisted_phase_is_settled_but_has_no_recognized_status() {
        let unknown = Projection {
            decision_present: true,
            phase: None,
            proposed_slot: Slot::RightSidebar,
            data: None,
        };
        assert!(!unknown.offer());
        assert_eq!(Phase::parse("archived"), None);
    }

    #[test]
    fn custom_creation_requires_text_and_preserves_the_default_slot_in_its_payload() {
        let empty = projection(None);
        let mut form = Form::default();
        let mut dismissed = false;
        form.select(Location::Custom);
        assert!(form.info_open(&empty, dismissed));
        assert!(form.begin(&empty, Verb::Create, &mut dismissed).is_none());
        form.set_custom("  beside the editor  ".into());
        let command = form.begin(&empty, Verb::Create, &mut dismissed).unwrap();
        assert_eq!(
            command.placement,
            Some(Placement {
                slot: Slot::RightSidebar,
                custom_location: Some("beside the editor".into())
            })
        );
        assert!(dismissed);
        assert!(form.begin(&empty, Verb::Dismiss, &mut dismissed).is_none());
        assert!(form.settle(command, Reply::TransportLost));
        assert_eq!(form.error(), Some("transport"));
    }

    #[test]
    fn receipt_data_drives_retry_placement_and_refusal_copy_is_bounded() {
        let data = PageData {
            slot: Slot::Page,
            custom_location: Some("near the composer".into()),
            bundle_name: None,
            application: None,
        };
        let projection = Projection {
            decision_present: true,
            phase: Some(Phase::Cancelled),
            proposed_slot: Slot::RightSidebar,
            data: Some(&data),
        };
        assert!(projection.offer());
        let mut form = Form::default();
        let mut dismissed = true;
        let command = form
            .begin(&projection, Verb::Create, &mut dismissed)
            .unwrap();
        assert_eq!(
            command.placement,
            Some(Placement {
                slot: Slot::Page,
                custom_location: Some("near the composer".into())
            })
        );
        assert!(form.settle(command, Reply::Unconfirmed("later-reason".into())));
        assert_eq!(form.error(), Some("unavailable"));
        let command = form
            .begin(&projection, Verb::Create, &mut dismissed)
            .unwrap();
        assert!(form.settle(command, Reply::Refused("source-missing".into())));
        assert_eq!(form.error(), Some("source-missing"));
    }

    #[test]
    fn undo_is_available_for_installed_and_kept_receipts_without_a_payload() {
        for phase in [Phase::Installed, Phase::Kept] {
            let projection = Projection {
                decision_present: true,
                phase: Some(phase),
                proposed_slot: Slot::RightSidebar,
                data: None,
            };
            let mut form = Form::default();
            let mut dismissed = true;
            assert!(
                form.begin(&projection, Verb::Undo, &mut dismissed)
                    .unwrap()
                    .placement
                    .is_none()
            );
        }
    }

    #[test]
    fn decision_projection_preserves_unknown_phase_and_invalid_data_independently() {
        let decision = Decision::parse("archived", Some(&json!({"slot":"elsewhere"})));
        assert_eq!(decision.phase, None);
        assert_eq!(decision.data, None);
        let projection = decision.projection(Slot::RightSidebar);
        assert!(!projection.offer());
        let valid = Decision::parse(
            "cancelled",
            Some(&json!({"slot":"page","customLocation":"there"})),
        );
        let projection = valid.projection(Slot::RightSidebar);
        assert!(projection.offer());
        assert_eq!(projection.applied_slot(), Some(Slot::Page));
        assert_eq!(projection.applied_custom(), Some("there"));
    }

    #[test]
    fn placement_serializes_the_wire_fields_without_null_or_empty_optional_keys() {
        assert_eq!(
            Placement {
                slot: Slot::Page,
                custom_location: None
            }
            .fields(),
            json!({"slot":"page"})
        );
        assert_eq!(
            Placement {
                slot: Slot::RightSidebar,
                custom_location: Some("".into())
            }
            .fields(),
            json!({"slot":"sidebar-right","customLocation":""})
        );
    }

    #[test]
    fn mount_registers_copy_and_body_with_one_shared_preference() {
        struct Harness {
            locale: Option<fn(dsh_ui_prelude::Locale, &str) -> Option<&'static str>>,
            stores: Vec<BodyFactory>,
        }
        struct Handle;
        impl Registry for Harness {
            type LocaleRegistration = Handle;
            type BodyRegistration = Handle;
            fn register_locale(
                &mut self,
                namespace: &'static str,
                lookup: fn(dsh_ui_prelude::Locale, &str) -> Option<&'static str>,
            ) -> Handle {
                assert_eq!(namespace, LOCALE);
                self.locale = Some(lookup);
                Handle
            }
            fn register_body(
                &mut self,
                action: &'static str,
                namespace: &'static str,
                body: BodyFactory,
            ) -> Handle {
                assert_eq!(action, ACTION);
                assert_eq!(namespace, LOCALE);
                self.stores.push(body);
                Handle
            }
        }
        let mut harness = Harness {
            locale: None,
            stores: Vec::new(),
        };
        let mounted = mount(&mut harness, None);
        assert_eq!(harness.stores.len(), 1);
        assert_eq!(
            (harness.locale.unwrap())(dsh_ui_prelude::Locale::En, "heading"),
            Some("Personalized pages")
        );
        assert!(!mounted.info_dismissed.snapshot());
    }
}
