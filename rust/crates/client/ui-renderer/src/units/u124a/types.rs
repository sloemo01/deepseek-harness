use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use dsh_ui_prelude::gpui::AnyElement;

/// Type-erased owner props. Business domains downcast through their narrow
/// documented facade; the registry itself never interprets owner data.
pub type OwnerProps = Rc<dyn Any>;

/// Type-erased inject face or matched chain value.
pub type Value = Rc<dyn Any>;

/// Rendering surface for one entry. Receiving `&RenderInput` keeps closures
/// independent of a particular registry incarnation.
pub type Component = Rc<dyn Fn(&RenderInput) -> Result<AnyElement, RenderError>>;

/// Strict UI scope. `SessionMaybe` is the optional counterpart of `Session`;
/// the same adapter resolves both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SlotScope {
    Root,
    Session,
    SessionMaybe,
    Workspace,
}

/// Slot consumption shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SlotKind {
    /// At most one shadowing winner per cell.
    Single,
    /// Every live entry in registration/priority order.
    Ordered,
    /// Entries routed by their pure selector, ordered by explicit priority.
    Chain,
}

/// Declaration of one extension position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotSpec {
    pub kind: SlotKind,
    pub scope: SlotScope,
    /// Inline entries participate in their parent's layout rather than an
    /// asynchronously positioned overlay.
    pub inline: bool,
}

impl SlotSpec {
    pub const fn single(scope: SlotScope) -> Self {
        Self {
            kind: SlotKind::Single,
            scope,
            inline: false,
        }
    }

    pub const fn chain(scope: SlotScope) -> Self {
        Self {
            kind: SlotKind::Chain,
            scope,
            inline: false,
        }
    }
}

/// Pure chain routing selector. `None` means this entry does not match the
/// current owner props; a value is exposed as `matched` to the component.
pub type ChainSelector = Rc<dyn Fn(&OwnerProps) -> Option<Value>>;

/// Ordinary slot registration options after type erasure.
pub struct EntryOptions {
    pub name: String,
    pub children: HashMap<String, SlotSpec>,
    pub key: Option<String>,
    pub id: Option<String>,
    pub order: Option<i32>,
    pub label: Option<String>,
    pub priority: Option<i32>,
    pub select: Option<ChainSelector>,
    pub locale: Option<String>,
    pub inject: Option<Rc<dyn Fn() -> HashMap<String, Value>>>,
    pub registrant: Option<String>,
    pub module: Option<String>,
}

impl EntryOptions {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            children: HashMap::new(),
            key: None,
            id: None,
            order: None,
            label: None,
            priority: None,
            select: None,
            locale: None,
            inject: None,
            registrant: None,
            module: None,
        }
    }
}

/// Reusable factory registration options.
pub struct FactoryOptions {
    pub name: String,
    pub scope: SlotScope,
    pub children: HashMap<String, SlotSpec>,
    pub locale: Option<String>,
    pub inject: Option<Rc<dyn Fn() -> HashMap<String, Value>>>,
    pub registrant: Option<String>,
}

impl FactoryOptions {
    pub fn new(name: impl Into<String>, scope: SlotScope) -> Self {
        Self {
            name: name.into(),
            scope,
            children: HashMap::new(),
            locale: None,
            inject: None,
            registrant: None,
        }
    }
}

/// Stored ordinary entry. Identity is stable for the registration lifetime;
/// clones share the same component/disposal identity.
#[derive(Clone)]
pub struct StoredEntry {
    pub options: Rc<EntryOptions>,
    pub component: Component,
    pub sequence: u64,
    pub abdicated: bool,
}

/// Stored reusable factory definition.
#[derive(Clone)]
pub struct StoredFactory {
    pub options: Rc<FactoryOptions>,
    pub component: Component,
    pub sequence: u64,
}

/// Data supplied to a component at render time.
pub struct RenderInput<'a> {
    pub slot_name: &'a str,
    pub owner: OwnerProps,
    pub matched: Option<Value>,
    pub inject: Rc<HashMap<String, Value>>,
    pub render_slot: Rc<dyn Fn(&str, OwnerProps) -> Result<AnyElement, RenderError>>,
    pub render_slot_chain: Rc<dyn Fn(&str, OwnerProps) -> Result<AnyElement, RenderError>>,
    pub render_factory_slot:
        Rc<dyn Fn(&str, HashMap<String, Value>) -> Result<AnyElement, RenderError>>,
}

/// Coded composition failures. They are errors, not silent fallback, because
/// an unauthorized or stale composition otherwise misstates authority.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderError {
    UndeclaredSlot(String),
    SlotOwnership(String),
    StaleAuthorization(String),
    RendererNotInstalled,
    EmptyRoot,
    ScopeUnavailable(String),
    ComponentPanic(String),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UndeclaredSlot(key) => write!(f, "slot '{key}' is not declared"),
            Self::SlotOwnership(message)
            | Self::StaleAuthorization(message)
            | Self::ComponentPanic(message) => write!(f, "{message}"),
            Self::RendererNotInstalled => write!(f, "slot renderer not installed"),
            Self::EmptyRoot => write!(f, "'root' has no registration"),
            Self::ScopeUnavailable(scope) => write!(f, "slot scope '{scope}' has no adapter"),
        }
    }
}

impl std::error::Error for RenderError {}

/// Root-source contribution face. Values are bare stable props/sources in the
/// browser; native adapters expose them as type-erased values here.
#[derive(Clone, Default)]
pub struct RootContribution {
    pub hooks: HashMap<String, Value>,
    pub keyed_hooks: HashMap<String, Value>,
    pub props: HashMap<String, Value>,
}

/// Materialized root binding produced atomically from all contributions.
#[derive(Clone, Default)]
pub struct RootBinding {
    pub hooks: HashMap<String, Value>,
    pub keyed_hooks: HashMap<String, Value>,
    pub props: HashMap<String, Value>,
}
