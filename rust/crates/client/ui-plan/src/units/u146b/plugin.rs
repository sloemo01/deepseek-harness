//! Plugin composition body for the plan UI surface.
//!
//! Host services cross this unit boundary through narrow traits. The trait
//! methods mirror the TypeScript `ctx` service faces exactly enough for an
//! integrator to bind the Rust slot, sidebar, resource, session, conversation,
//! and remote-command services without giving this feature package access to a
//! whole application context.

use std::rc::Rc;

use dsh_prelude::futures::future::LocalBoxFuture;
use dsh_prelude::serde_json::Value;
use dsh_prelude::uuid::Uuid;

use super::behavior::{PlanReviewStore, create_plan_review_store, review_preview_address};
use super::plain_text::markdown_first_line;
use super::resource::{RemoteFailure, SessionHistory};
use super::{Address, Plan, Session};

/// Required services (`inject`), in declaration order.
pub const INJECT: [&str; 10] = [
    "slots",
    "remote",
    "remote.commands",
    "remote.session",
    "sessions",
    "locale",
    "uiConversation",
    "resources",
    "sidebarRight",
    "sidebarRightTabs",
];

/// Locale namespace owned by this plugin.
pub const PLAN_NAMESPACE: &str = "plan";
/// Stable contribution id shared by the sidebar tab type and slot registrations.
pub const PLAN_CONTRIBUTION_ID: &str = "@deepseek-ai/dsh-client-ui-plan";

/// Registration cleanup (`ctx.effect` disposer).
pub type Disposer = Box<dyn FnOnce()>;

/// A rejected remote command promise, preserving whether the thrown value was
/// itself a Remote failure. PlanChip stringifies a thrown Remote failure to its
/// diagnostic message, without appending its code a second time.
#[derive(Clone, Debug, PartialEq)]
pub enum CommandRejection {
    Remote(RemoteFailure),
    Message(String),
}

impl CommandRejection {
    pub fn user_message(&self) -> String {
        match self {
            Self::Remote(failure) => failure.message.clone(),
            Self::Message(message) => message.clone(),
        }
    }
}

/// Future produced by the injected `/plan off` callback. The outer error is a
/// promise rejection; the inner result is the command face's Remote result.
pub type ExitPlanFuture = LocalBoxFuture<'static, Result<Option<String>, CommandRejection>>;

/// Execute `/plan off`; admitted success is `None`, user-visible failure copy
/// is `Some`, and transport rejection is the outer error.
pub type ExitPlanMode = Rc<dyn Fn() -> ExitPlanFuture>;

/// Open one logged invocation in this Session's right sidebar.
pub type OpenPlanCallback = Rc<dyn Fn(&str)>;

/// Open one pending review in this Session's right sidebar.
pub type OpenReviewCallback = Rc<dyn Fn(&PlanReview, &str)>;

/// Read the live submitted-plan collection for one numeric Turn.
pub trait TurnPlans {
    fn snapshot(&self) -> Vec<Plan>;
}

/// `ctx.uiConversation.binding(binding).target('chat')`, narrowed to the
/// turn-keyed data source used by this package.
pub trait ConversationPlans {
    fn turn_data_source(&self, session_id: &str, turn: u64) -> Option<Rc<dyn TurnPlans>>;
}

/// `ctx.sessions` narrowed to binding existence and subagent addressing.
pub trait SessionAddresses {
    fn has_binding(&self, session_id: &str) -> bool;
    fn subagent_address(&self, session_id: &str) -> Option<Session>;
}

/// `ctx.remote.commands.execute`, retaining the Remote-result/throw split.
pub trait CommandsRemote {
    fn execute_plan_off(
        &self,
        session_id: &str,
    ) -> LocalBoxFuture<'static, Result<Result<Option<Value>, RemoteFailure>, CommandRejection>>;
}

/// The Session on screen whose right Sidebar receives review opens.
pub trait MountedSidebar {
    fn session_id(&self) -> Option<String>;
}

/// `ctx.sidebarRight.openResource`; temporary review documents travel only in
/// navigation params and are never persisted by this package.
pub trait SidebarRight {
    fn open_logged_resource(&self, address: &str);
    fn open_review_resource(&self, address: &str, document: PlanDocumentParams);
    fn mounted(&self) -> Rc<dyn MountedSidebar>;
}

/// Temporary review params (`planReview`) for in-memory navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanDocumentParams {
    pub markdown: String,
    pub title: String,
}

/// Pending review owner data used by the opener.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanReview {
    pub plan: String,
    pub call_id: Option<String>,
}

/// Sidebar tab type registration (`sidebarRightTabs.register`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarTypeRegistration {
    pub id: &'static str,
    pub kind: &'static str,
    pub patterns: [&'static str; 2],
    pub priority: &'static str,
}

impl Default for SidebarTypeRegistration {
    fn default() -> Self {
        Self {
            id: PLAN_CONTRIBUTION_ID,
            kind: "plan",
            patterns: ["dsh-resource://plan/**", "dsh-resource://plan-review/**"],
            priority: "builtin",
        }
    }
}

/// `locale.register(NS, dictionaries)`; the concrete locale service owns the
/// dictionaries generated in `copy.rs`.
pub trait LocaleRegistration {
    fn register_plan_dictionaries(&self) -> Disposer;
}

/// `uiConversation.events.register(planDefinition)`.
pub trait ConversationDefinitionRegistration {
    fn register_plan_definition(&self) -> Disposer;
}

/// `resources.register(planResourceProvider(ctx.remote.session))`.
pub trait PlanResourceRegistration {
    fn register_plan_resource(&self, history: Rc<dyn SessionHistory>) -> Disposer;
}

/// `sidebarRightTabs.register` for the plan document type.
pub trait SidebarTypeRegistry {
    fn register_plan_type(&self, registration: SidebarTypeRegistration) -> Disposer;
}

/// Reactive `sidebarRight.mounted` hook exposed to the review opener.
pub type SidebarMountedHook = Rc<dyn MountedSidebar>;

/// Live turn-plan lookup exposed to the transcript cards.
pub type PlansForTurn = Rc<dyn Fn(u64) -> Rc<dyn TurnPlans>>;

/// Injected face of `conversation.chat.turnTail`.
#[derive(Clone)]
pub struct PlanCardsInjected {
    pub open_plan: OpenPlanCallback,
    pub plans: PlansForTurn,
}

/// Injected face of `conversation.plan-review.actions`.
#[derive(Clone)]
pub struct PlanReviewInjected {
    pub open_review: OpenReviewCallback,
    pub sidebar_mounted: SidebarMountedHook,
}

/// Surface enum mapped by the slot/render integration layer to the GPUI
/// adapters in `view.rs`.
#[derive(Clone)]
pub enum PlanSurface {
    TurnTail(Rc<dyn Fn(&str) -> PlanCardsInjected>),
    ReviewActions(Rc<dyn Fn(&str) -> PlanReviewInjected>),
    SidebarPreview,
    SidebarTitle,
    InputPlan(Rc<dyn Fn(&str) -> ExitPlanMode>),
}

/// Factory for the Session-scoped review store instantiated by the Slots framework.
pub type PlanReviewStoreFactory = Rc<dyn Fn() -> PlanReviewStore>;

/// One slots registration.
#[derive(Clone)]
pub struct SlotRegistration {
    pub name: &'static str,
    pub id: Option<&'static str>,
    pub key: Option<&'static str>,
    pub locale: Option<&'static str>,
    /// Store factory declared on registrations whose component uses the review store.
    /// The framework instantiates one store per Session scope rather than sharing
    /// state across Sessions.
    pub store: Option<PlanReviewStoreFactory>,
    pub surface: PlanSurface,
}

/// `ctx.slots`, including late seat injection semantics.
pub trait SlotRegistry {
    fn inject(&self, name: &'static str, factory: Rc<dyn Fn() -> SlotRegistration>) -> Disposer;
}

/// Root services closed over by `apply`.
#[derive(Clone)]
pub struct PlanPluginDeps {
    pub slots: Rc<dyn SlotRegistry>,
    pub commands: Rc<dyn CommandsRemote>,
    pub history: Rc<dyn SessionHistory>,
    pub sessions: Rc<dyn SessionAddresses>,
    pub locale: Rc<dyn LocaleRegistration>,
    pub conversation_definitions: Rc<dyn ConversationDefinitionRegistration>,
    pub conversation_plans: Rc<dyn ConversationPlans>,
    pub resources: Rc<dyn PlanResourceRegistration>,
    pub sidebar_right: Rc<dyn SidebarRight>,
    pub sidebar_types: Rc<dyn SidebarTypeRegistry>,
}

/// All effects owned by one plugin composition.
pub struct PlanPlugin {
    disposers: Vec<Disposer>,
    pub review_window: String,
}

impl PlanPlugin {
    pub fn disposer_count(&self) -> usize {
        self.disposers.len()
    }

    /// Dispose in reverse registration order, as a composition effect owner does.
    pub fn dispose(self) {
        for disposer in self.disposers.into_iter().rev() {
            disposer();
        }
    }
}

fn address_for(sessions: &Rc<dyn SessionAddresses>, session_id: &str, call_id: &str) -> Address {
    let session = sessions
        .subagent_address(session_id)
        .unwrap_or_else(|| Session::Main(session_id.to_owned()));
    Address {
        session,
        call_id: call_id.to_owned(),
    }
}

fn open_plan(
    sessions: &Rc<dyn SessionAddresses>,
    sidebar_right: &Rc<dyn SidebarRight>,
    session_id: &str,
    call_id: &str,
) {
    let address = address_for(sessions, session_id, call_id).encode();
    sidebar_right.open_logged_resource(&address);
}

fn open_review(
    sessions: &Rc<dyn SessionAddresses>,
    sidebar_right: &Rc<dyn SidebarRight>,
    review_window: &str,
    session_id: &str,
    review: &PlanReview,
    request_key: &str,
) {
    if let Some(call_id) = &review.call_id {
        open_plan(sessions, sidebar_right, session_id, call_id);
        return;
    }
    let request_key = format!("{review_window}:{request_key}");
    let address = review_preview_address(session_id, &request_key);
    sidebar_right.open_review_resource(
        &address,
        PlanDocumentParams {
            markdown: review.plan.clone(),
            title: markdown_first_line(&review.plan),
        },
    );
}

fn exit_plan_mode(deps: &PlanPluginDeps, session_id: &str) -> ExitPlanMode {
    let commands = deps.commands.clone();
    let session_id = session_id.to_owned();
    Rc::new(move || {
        let commands = commands.clone();
        let session_id = session_id.clone();
        Box::pin(async move {
            let result = commands.execute_plan_off(&session_id).await?;
            Ok(match result {
                Err(failure) => Some(format!("{} ({})", failure.message, failure.code)),
                Ok(None) => Some("unknown command: /plan off".to_owned()),
                Ok(Some(_)) => None,
            })
        })
    })
}

/// Register dictionaries, Conversation projection, resources, sidebar previews,
/// transcript cards, review openers, and the composer chip.
pub fn apply(deps: PlanPluginDeps) -> PlanPlugin {
    let review_window = Uuid::new_v4().to_string();
    let review_store_factory: PlanReviewStoreFactory =
        Rc::new(create_plan_review_store as fn() -> PlanReviewStore);
    let mut disposers = Vec::new();
    disposers.push(deps.locale.register_plan_dictionaries());
    disposers.push(deps.conversation_definitions.register_plan_definition());
    disposers.push(deps.resources.register_plan_resource(deps.history.clone()));
    disposers.push(
        deps.sidebar_types
            .register_plan_type(SidebarTypeRegistration::default()),
    );

    let turn_tail_deps = deps.clone();
    disposers.push(deps.slots.inject(
        "conversation.chat.turnTail",
        Rc::new(move || {
            let deps = turn_tail_deps.clone();
            SlotRegistration {
                name: "conversation.chat.turnTail",
                id: Some(PLAN_CONTRIBUTION_ID),
                key: None,
                locale: Some(PLAN_NAMESPACE),
                store: None,
                surface: PlanSurface::TurnTail(Rc::new(move |session_id| {
                    let deps = deps.clone();
                    let open_deps = deps.clone();
                    let session = session_id.to_owned();
                    let open_session = session.clone();
                    if !deps.sessions.has_binding(&session) {
                        panic!("ui-plan: unknown session \"{session}\"");
                    }
                    PlanCardsInjected {
                        open_plan: Rc::new(move |call_id| {
                            open_plan(
                                &open_deps.sessions,
                                &open_deps.sidebar_right,
                                &open_session,
                                call_id,
                            )
                        }),
                        plans: Rc::new(move |turn| {
                            deps.conversation_plans
                                .turn_data_source(&session, turn)
                                .unwrap_or_else(|| panic!("ui-plan: Chat target is unavailable"))
                        }),
                    }
                })),
            }
        }),
    ));

    let review_deps = deps.clone();
    let review_window_for_slot = review_window.clone();
    let review_store_for_slot = review_store_factory.clone();
    disposers.push(deps.slots.inject(
        "conversation.plan-review.actions",
        Rc::new(move || {
            let deps = review_deps.clone();
            let window = review_window_for_slot.clone();
            let store = review_store_for_slot.clone();
            SlotRegistration {
                name: "conversation.plan-review.actions",
                id: Some(PLAN_CONTRIBUTION_ID),
                key: None,
                locale: Some(PLAN_NAMESPACE),
                store: Some(store.clone()),
                surface: PlanSurface::ReviewActions(Rc::new(move |session_id| {
                    let deps = deps.clone();
                    let window = window.clone();
                    let session = session_id.to_owned();
                    let sidebar_mounted = deps.sidebar_right.mounted();
                    PlanReviewInjected {
                        open_review: Rc::new(move |review, request_key| {
                            open_review(
                                &deps.sessions,
                                &deps.sidebar_right,
                                &window,
                                &session,
                                review,
                                request_key,
                            )
                        }),
                        sidebar_mounted,
                    }
                })),
            }
        }),
    ));

    for (seat, surface) in [
        ("sidebar.right.pane.tab", PlanSurface::SidebarPreview),
        ("sidebar.right.pane.tab.title", PlanSurface::SidebarTitle),
    ] {
        disposers.push(deps.slots.inject(
            seat,
            Rc::new(move || SlotRegistration {
                name: seat,
                id: None,
                key: Some(PLAN_CONTRIBUTION_ID),
                locale: (surface_is_preview(&surface)).then_some(PLAN_NAMESPACE),
                store: None,
                surface: surface.clone(),
            }),
        ));
    }

    let chip_deps = deps.clone();
    disposers.push(deps.slots.inject(
        "conversation.input.plan",
        Rc::new(move || {
            let deps = chip_deps.clone();
            SlotRegistration {
                name: "conversation.input.plan",
                id: None,
                key: None,
                locale: Some(PLAN_NAMESPACE),
                store: None,
                surface: PlanSurface::InputPlan(Rc::new(move |session_id| {
                    exit_plan_mode(&deps, session_id)
                })),
            }
        }),
    ));

    PlanPlugin {
        disposers,
        review_window,
    }
}

fn surface_is_preview(surface: &PlanSurface) -> bool {
    matches!(surface, PlanSurface::SidebarPreview)
}

/// `canOpen` for the sidebar type: either a validated logged plan address or a
/// syntactically temporary review-preview address.
pub fn can_open_sidebar_address(address: &str) -> bool {
    Address::parse(address).is_some() || super::behavior::is_review_preview_address(address)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Sessions;
    impl SessionAddresses for Sessions {
        fn has_binding(&self, _: &str) -> bool {
            true
        }

        fn subagent_address(&self, session_id: &str) -> Option<Session> {
            (session_id == "child").then(|| Session::Subagent {
                parent_id: "parent".into(),
                child_id: "child".into(),
                mode: super::super::SubagentMode::Continuable,
            })
        }
    }

    struct Sidebar {
        logged: RefCell<Vec<String>>,
        reviews: RefCell<Vec<(String, PlanDocumentParams)>>,
    }

    impl SidebarRight for Sidebar {
        fn open_logged_resource(&self, address: &str) {
            self.logged.borrow_mut().push(address.to_owned());
        }

        fn open_review_resource(&self, address: &str, document: PlanDocumentParams) {
            self.reviews
                .borrow_mut()
                .push((address.to_owned(), document));
        }

        fn mounted(&self) -> Rc<dyn MountedSidebar> {
            struct Mounted;
            impl MountedSidebar for Mounted {
                fn session_id(&self) -> Option<String> {
                    Some("session".into())
                }
            }
            Rc::new(Mounted)
        }
    }

    #[test]
    fn logged_and_temporary_review_navigation_keep_their_distinct_addresses() {
        let sidebar = Rc::new(Sidebar {
            logged: RefCell::new(Vec::new()),
            reviews: RefCell::new(Vec::new()),
        });
        let sessions: Rc<dyn SessionAddresses> = Rc::new(Sessions);
        let sidebar_right: Rc<dyn SidebarRight> = sidebar.clone();
        open_review(
            &sessions,
            &sidebar_right,
            "window",
            "child",
            &PlanReview {
                plan: "# Temporary".into(),
                call_id: Some("call".into()),
            },
            "request",
        );
        open_review(
            &sessions,
            &sidebar_right,
            "window",
            "child",
            &PlanReview {
                plan: "# Temporary".into(),
                call_id: None,
            },
            "request",
        );
        assert_eq!(
            sidebar.logged.borrow().as_slice(),
            ["dsh-resource://plan/subagent/parent/child/continuable/call"]
        );
        assert_eq!(
            sidebar.reviews.borrow()[0].0,
            "dsh-resource://plan-review/child/window%3Arequest"
        );
        assert_eq!(sidebar.reviews.borrow()[0].1.title, "Temporary");
    }
}
