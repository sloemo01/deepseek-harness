//! Loader-entry activation audit used before the native shell mounts.
//!
//! The strings in this module are part of the web boot contract: required-entry
//! failures are thrown as one report, while optional-entry failures produce one
//! warning and do not stop their active siblings.

use std::collections::BTreeSet;

/// Entry names whose presence defines a usable client.
pub const REQUIRED_CLIENT_ENTRY_NAMES: [&str; 8] = [
    "@deepseek-ai/dsh-client-modules",
    "@deepseek-ai/dsh-api-session-controller",
    "@deepseek-ai/dsh-client-ui-renderer",
    "@deepseek-ai/dsh-client-ui-layout",
    "@deepseek-ai/dsh-client-ui-session",
    "@deepseek-ai/dsh-client-ui-session-status",
    "@deepseek-ai/dsh-client-ui-chat",
    "@deepseek-ai/dsh-client-ui-sidebar",
];

/// Value mirror of Cordis's numeric fiber states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum FiberState {
    Pending = 0,
    Loading = 1,
    Active = 2,
    Failed = 3,
    Disposed = 4,
    Unloading = 5,
}

impl FiberState {
    pub fn from_number(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Pending),
            1 => Some(Self::Loading),
            2 => Some(Self::Active),
            3 => Some(Self::Failed),
            4 => Some(Self::Disposed),
            5 => Some(Self::Unloading),
            _ => None,
        }
    }

    pub fn label(self) -> LoaderEntryState {
        match self {
            Self::Pending => LoaderEntryState::Pending,
            Self::Loading => LoaderEntryState::Loading,
            Self::Active => LoaderEntryState::Active,
            Self::Failed => LoaderEntryState::Failed,
            Self::Disposed => LoaderEntryState::Disposed,
            Self::Unloading => LoaderEntryState::Unloading,
        }
    }
}

/// Source loader-status labels indexed by Cordis's numeric fiber states.
pub const STATE_LABELS: [LoaderEntryState; 6] = [
    LoaderEntryState::Pending,
    LoaderEntryState::Loading,
    LoaderEntryState::Active,
    LoaderEntryState::Failed,
    LoaderEntryState::Disposed,
    LoaderEntryState::Unloading,
];

/// One entry's projected lower-case fiber state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LoaderEntryState {
    Pending,
    Loading,
    Active,
    Failed,
    Disposed,
    Unloading,
}

/// Public label vocabulary exported by the source loader-status module.
pub type EntryStateLabel = LoaderEntryState;

impl LoaderEntryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Loading => "loading",
            Self::Active => "active",
            Self::Failed => "failed",
            Self::Disposed => "disposed",
            Self::Unloading => "unloading",
        }
    }
}

/// Structural projection of one Cordis fiber needed by the activation audit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FiberProjection {
    pub state: LoaderEntryState,
    /// Declared injection keys in their original insertion order.
    pub inject: Vec<String>,
    /// The display text of the activation error recorded by a settled failed fiber.
    pub activation_error: Option<String>,
}

impl FiberProjection {
    pub fn new(state: LoaderEntryState) -> Self {
        Self {
            state,
            inject: Vec::new(),
            activation_error: None,
        }
    }
}

/// Structural projection of one Loader entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoaderEntryProjection {
    pub name: String,
    pub fiber: Option<FiberProjection>,
}

impl LoaderEntryProjection {
    pub fn fiberless(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            fiber: None,
        }
    }

    pub fn with_fiber(name: impl Into<String>, fiber: FiberProjection) -> Self {
        Self {
            name: name.into(),
            fiber: Some(fiber),
        }
    }
}

/// One inactive entry and the exact reason text the audit assigns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivationFailure {
    pub name: String,
    pub reason: String,
    pub required: bool,
}

impl ActivationFailure {
    /// Line used in a required-entry failure report.
    pub fn fatal_line(&self) -> String {
        format!(
            "{}{}: {}",
            self.name,
            if self.required { " (required)" } else { "" },
            self.reason
        )
    }

    /// Line used in an optional-entry warning report.
    pub fn warning_line(&self) -> String {
        format!("{}: {}", self.name, self.reason)
    }
}

/// Result of auditing every Loader entry after quiescence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntriesAudit {
    Active,
    Warning {
        failures: Vec<ActivationFailure>,
        message: String,
    },
    Fatal {
        failures: Vec<ActivationFailure>,
        message: String,
    },
}

impl EntriesAudit {
    pub fn failures(&self) -> &[ActivationFailure] {
        match self {
            Self::Active => &[],
            Self::Warning { failures, .. } | Self::Fatal { failures, .. } => failures,
        }
    }

    pub fn message(&self) -> Option<&str> {
        match self {
            Self::Active => None,
            Self::Warning { message, .. } | Self::Fatal { message, .. } => Some(message),
        }
    }
}

pub fn is_required_client_entry(name: &str) -> bool {
    REQUIRED_CLIENT_ENTRY_NAMES.contains(&name)
}

fn entry_noun(count: usize) -> &'static str {
    if count == 1 { "entry" } else { "entries" }
}

fn pending_reason(missing: &[String]) -> String {
    let noun = if missing.len() == 1 {
        "service"
    } else {
        "services"
    };
    format!(
        "pending (waiting for {noun}: {})",
        if missing.is_empty() {
            "unknown".to_owned()
        } else {
            missing.join(", ")
        }
    )
}

fn failure_reason(
    entry: &LoaderEntryProjection,
    import_error: &impl Fn(&str) -> Option<String>,
    service_available: &impl Fn(&str) -> bool,
) -> Option<String> {
    let Some(fiber) = &entry.fiber else {
        return Some(match import_error(&entry.name) {
            Some(error) => format!("import failed: {error}"),
            None => "import failed (see console for the import error)".to_owned(),
        });
    };
    match fiber.state {
        LoaderEntryState::Active => None,
        LoaderEntryState::Pending => {
            let missing: Vec<_> = fiber
                .inject
                .iter()
                .filter(|service| !service_available(service.as_str()))
                .cloned()
                .collect();
            Some(pending_reason(&missing))
        }
        LoaderEntryState::Failed => Some(match &fiber.activation_error {
            Some(error) => format!("failed: {error}"),
            None => "failed".to_owned(),
        }),
        state => Some(state.as_str().to_owned()),
    }
}

/// Source-shaped assertion API: success or the fatal audit report.
///
/// Optional failures remain warnings and therefore return success here, exactly as
/// the source assertion logs them separately instead of throwing.
pub fn assert_entries_active(
    entries: &[LoaderEntryProjection],
    import_error: impl Fn(&str) -> Option<String>,
    service_available: impl Fn(&str) -> bool,
) -> Result<(), String> {
    match audit_entries(entries, import_error, service_available) {
        EntriesAudit::Fatal { message, .. } => Err(message),
        EntriesAudit::Active | EntriesAudit::Warning { .. } => Ok(()),
    }
}

/// Audit entries that failed import/apply or still wait on missing services.
///
/// `import_error` is the module system's recorded import failure for a fiberless
/// entry. `service_available` answers whether the root context currently has a
/// service. Input order is report order, matching the Loader's entry iteration.
pub fn audit_entries(
    entries: &[LoaderEntryProjection],
    import_error: impl Fn(&str) -> Option<String>,
    service_available: impl Fn(&str) -> bool,
) -> EntriesAudit {
    let failures: Vec<_> = entries
        .iter()
        .filter_map(|entry| {
            failure_reason(entry, &import_error, &service_available).map(|reason| {
                ActivationFailure {
                    required: is_required_client_entry(&entry.name),
                    name: entry.name.clone(),
                    reason,
                }
            })
        })
        .collect();
    if failures.is_empty() {
        return EntriesAudit::Active;
    }
    let required = failures.iter().filter(|failure| failure.required).count();
    if required > 0 {
        let lines = failures
            .iter()
            .map(ActivationFailure::fatal_line)
            .collect::<Vec<_>>()
            .join("\n");
        return EntriesAudit::Fatal {
            failures,
            message: format!(
                "web boot: {required} required {} did not activate\n{lines}",
                entry_noun(required)
            ),
        };
    }
    let count = failures.len();
    let lines = failures
        .iter()
        .map(ActivationFailure::warning_line)
        .collect::<Vec<_>>()
        .join("\n");
    EntriesAudit::Warning {
        failures,
        message: format!(
            "web boot: warning: {count} {} did not activate\n{lines}",
            entry_noun(count)
        ),
    }
}

/// The set difference Cordis reports as still missing for a pending fiber.
pub fn missing_services(
    inject: &[String],
    service_available: impl Fn(&str) -> bool,
) -> Vec<String> {
    inject
        .iter()
        .filter(|service| !service_available(service.as_str()))
        .cloned()
        .collect()
}

/// Required names as a set-shaped helper for integrations that reconcile rosters.
pub fn required_client_entry_set() -> BTreeSet<&'static str> {
    REQUIRED_CLIENT_ENTRY_NAMES.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUIRED_ID: &str = "@deepseek-ai/dsh-client-ui-chat";
    const OTHER_REQUIRED_ID: &str = "@deepseek-ai/dsh-client-ui-layout";

    fn fiber(state: LoaderEntryState, inject: &[&str]) -> FiberProjection {
        FiberProjection {
            state,
            inject: inject.iter().map(|service| (*service).to_owned()).collect(),
            activation_error: None,
        }
    }

    #[test]
    fn numeric_fiber_states_project_to_the_boot_page_vocabulary() {
        assert_eq!(FiberState::from_number(0), Some(FiberState::Pending));
        assert_eq!(FiberState::from_number(5), Some(FiberState::Unloading));
        assert_eq!(FiberState::from_number(6), None);
        assert_eq!(FiberState::Active.label().as_str(), "active");
        assert_eq!(LoaderEntryState::Unloading.as_str(), "unloading");
    }

    #[test]
    fn optional_failures_produce_one_exactly_formatted_warning() {
        let mut broken = fiber(LoaderEntryState::Failed, &[]);
        broken.activation_error = Some("TypeError: apply boom".into());
        let entries = [
            LoaderEntryProjection::fiberless("lost"),
            LoaderEntryProjection::with_fiber(
                "waiting",
                fiber(LoaderEntryState::Pending, &["present", "a", "b"]),
            ),
            LoaderEntryProjection::with_fiber("opaque", fiber(LoaderEntryState::Pending, &[])),
            LoaderEntryProjection::with_fiber("broken", broken),
        ];
        let audit = audit_entries(&entries, |_| None, |service| service == "present");
        assert_eq!(
            audit.message(),
            Some(
                "web boot: warning: 4 entries did not activate\n\
lost: import failed (see console for the import error)\n\
waiting: pending (waiting for services: a, b)\n\
opaque: pending (waiting for services: unknown)\n\
broken: failed: TypeError: apply boom"
            )
        );
        assert!(matches!(audit, EntriesAudit::Warning { .. }));
    }

    #[test]
    fn required_failures_reject_and_list_every_inactive_entry() {
        let mut optional = fiber(LoaderEntryState::Failed, &[]);
        optional.activation_error = Some("RangeError: out of range".into());
        let entries = [
            LoaderEntryProjection::fiberless(REQUIRED_ID),
            LoaderEntryProjection::with_fiber("optional", optional),
            LoaderEntryProjection::with_fiber(
                OTHER_REQUIRED_ID,
                fiber(LoaderEntryState::Pending, &["theme"]),
            ),
        ];
        let audit = audit_entries(&entries, |_| None, |_| false);
        assert_eq!(
            audit.message(),
            Some(
                "web boot: 2 required entries did not activate\n\
@deepseek-ai/dsh-client-ui-chat (required): import failed (see console for the import error)\n\
optional: failed: RangeError: out of range\n\
@deepseek-ai/dsh-client-ui-layout (required): pending (waiting for service: theme)"
            )
        );
        assert!(matches!(audit, EntriesAudit::Fatal { .. }));
    }

    #[test]
    fn recorded_import_errors_replace_the_console_fallback() {
        let entries = [
            LoaderEntryProjection::fiberless("lost"),
            LoaderEntryProjection::fiberless("quiet"),
        ];
        let audit = audit_entries(
            &entries,
            |name| {
                (name == "lost").then(|| {
                    "client-modules: could not load \"lost\": bundle script failed to load"
                        .to_owned()
                })
            },
            |_| false,
        );
        assert_eq!(
            audit.message(),
            Some(
                "web boot: warning: 2 entries did not activate\n\
lost: import failed: client-modules: could not load \"lost\": bundle script failed to load\n\
quiet: import failed (see console for the import error)"
            )
        );
    }
}
