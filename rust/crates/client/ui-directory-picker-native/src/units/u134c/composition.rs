//! Transactional slot-composition model for the native picker surface.
//!
//! The Rust slot registry and remote-access controller are owned by other
//! migration units. This module therefore expresses this package's exact part
//! of the composition behind small traits: select the Desktop picker when one
//! is present, install all three directory-flow occupants atomically while
//! `directoryPicker/pick` is allowed, and withdraw them in reverse order when
//! access or the plugin lifetime ends.

use super::flow::NativeFlowInjected;

pub const ACCESS_ENDPOINT: &str = "directoryPicker/pick";
pub const SLOTS: [&str; 3] = [
    "conversation.hero.workspace.directoryFlow",
    "sidebar.workspaces.directoryFlow",
    "workspace.picker.directoryFlow",
];
pub const INJECT: [&str; 3] = ["slots", "uiWorkspace", "remoteAccess"];

/// Exact picker-selection rule from the browser client: an existing local
/// Desktop bridge always wins; cancellation or failure never falls back to the
/// Host chooser.
pub fn select_picker(
    desktop: Option<NativeFlowInjected>,
    host: NativeFlowInjected,
) -> NativeFlowInjected {
    desktop.unwrap_or(host)
}

/// A slot contribution whose consumption withdraws that contribution.
///
/// Function disposers mirror Cordis effects directly; registry-specific guard
/// objects can implement the trait themselves when disposal needs registry
/// access.
pub trait DirectoryFlowRegistration {
    fn dispose(self);
}

impl<F> DirectoryFlowRegistration for F
where
    F: FnOnce(),
{
    fn dispose(self) {
        self()
    }
}

/// Narrow registry seam required by this plugin. Implementations are owned by
/// the native slot-registry integration layer, not by this unit.
pub trait DirectoryFlowSlots {
    type Registration: DirectoryFlowRegistration;
    type Error;

    fn register_directory_flow(
        &mut self,
        hole: &'static str,
        injected: &NativeFlowInjected,
    ) -> Result<Self::Registration, Self::Error>;
}

/// One installed contribution. `hole` is retained for diagnostics and for
/// integration assertions; withdrawal is owned by `guard`.
pub struct SlotContribution<R: DirectoryFlowSlots> {
    pub hole: &'static str,
    guard: R::Registration,
}

/// The complete three-hole installation.
///
/// Dropping the set withdraws contributions in reverse registration order, as
/// Cordis effect rollback does. The type intentionally has no partial state:
/// construction succeeds only after every hole is occupied.
pub struct RegistrationSet<R: DirectoryFlowSlots> {
    contributions: Vec<SlotContribution<R>>,
}

impl<R: DirectoryFlowSlots> RegistrationSet<R> {
    pub fn len(&self) -> usize {
        self.contributions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.contributions.is_empty()
    }

    pub fn holes(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.contributions
            .iter()
            .map(|contribution| contribution.hole)
    }

    pub fn withdraw(self) {
        drop(self);
    }
}

impl<R: DirectoryFlowSlots> std::fmt::Debug for RegistrationSet<R> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RegistrationSet")
            .field("holes", &self.holes().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl<R: DirectoryFlowSlots> Drop for RegistrationSet<R> {
    fn drop(&mut self) {
        while let Some(contribution) = self.contributions.pop() {
            contribution.guard.dispose();
        }
    }
}

fn rollback<R: DirectoryFlowSlots>(mut contributions: Vec<SlotContribution<R>>) {
    while let Some(contribution) = contributions.pop() {
        contribution.guard.dispose();
    }
}

/// Install the three native flow occupants as one transactional effect.
/// A conflict or load failure at any hole disposes every earlier contribution
/// before the original error is returned; no partial mix is observable.
pub fn install_directory_flows<R: DirectoryFlowSlots>(
    registry: &mut R,
    injected: &NativeFlowInjected,
) -> Result<RegistrationSet<R>, R::Error> {
    let mut contributions = Vec::with_capacity(SLOTS.len());
    for hole in SLOTS {
        match registry.register_directory_flow(hole, injected) {
            Ok(guard) => contributions.push(SlotContribution { hole, guard }),
            Err(error) => {
                rollback::<R>(contributions);
                return Err(error);
            }
        }
    }
    Ok(RegistrationSet { contributions })
}

/// Access-following installation controller.
///
/// `set_access(true)` installs synchronously on the rising answer and
/// reinstalls after a false interval; `set_access(false)` withdraws in reverse
/// order. Repeated identical answers are no-ops, matching `whenAccess`.
pub struct AccessComposition<R: DirectoryFlowSlots> {
    injected: NativeFlowInjected,
    registration: Option<RegistrationSet<R>>,
    stopped: bool,
}

impl<R: DirectoryFlowSlots> AccessComposition<R> {
    pub fn new(injected: NativeFlowInjected) -> Self {
        Self {
            injected,
            registration: None,
            stopped: false,
        }
    }

    pub fn injected(&self) -> &NativeFlowInjected {
        &self.injected
    }

    pub fn is_installed(&self) -> bool {
        self.registration.is_some()
    }

    pub fn holes(&self) -> Vec<&'static str> {
        self.registration
            .as_ref()
            .map(|registration| registration.holes().collect())
            .unwrap_or_default()
    }

    /// Retire the controller and withdraw any active installation. This is the
    /// explicit form of the source controller's fiber-disposal path.
    pub fn stop(&mut self) {
        self.stopped = true;
        self.registration = None;
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    pub fn set_access(
        &mut self,
        allowed: bool,
        registry: &mut R,
    ) -> Result<AccessChange, R::Error> {
        if self.stopped {
            return Ok(AccessChange::Unchanged);
        }
        if allowed {
            if self.registration.is_some() {
                return Ok(AccessChange::Unchanged);
            }
            match install_directory_flows(registry, &self.injected) {
                Ok(registration) => {
                    self.registration = Some(registration);
                    Ok(AccessChange::Installed)
                }
                Err(error) => {
                    // whenAccess retires a failed installation permanently: a
                    // later grant never retries a partially conflicting set.
                    self.stopped = true;
                    Err(error)
                }
            }
        } else {
            if self.registration.take().is_none() {
                return Ok(AccessChange::Unchanged);
            }
            Ok(AccessChange::Withdrawn)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessChange {
    Installed,
    Withdrawn,
    Unchanged,
}

/// Rust-native form of the client plugin body. It captures the same inputs as
/// the source closure and returns the live access-following composition. The
/// outer Cordis/remote-access binding is deliberately left to the integration
/// seam documented above.
pub fn apply<R: DirectoryFlowSlots>(
    registry: &mut R,
    access_allowed: bool,
    desktop: Option<NativeFlowInjected>,
    host: NativeFlowInjected,
) -> Result<AccessComposition<R>, R::Error> {
    let mut composition = AccessComposition::new(select_picker(desktop, host));
    composition.set_access(access_allowed, registry)?;
    Ok(composition)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::rc::Rc;

    use super::*;

    struct Guard {
        hole: &'static str,
        occupied: Rc<RefCell<BTreeSet<&'static str>>>,
        log: Rc<RefCell<Vec<String>>>,
    }

    impl DirectoryFlowRegistration for Guard {
        fn dispose(self) {
            self.occupied.borrow_mut().remove(self.hole);
            self.log.borrow_mut().push(format!("dispose:{}", self.hole));
        }
    }

    #[derive(Default)]
    struct Registry {
        occupied: Rc<RefCell<BTreeSet<&'static str>>>,
        fail_at: Option<&'static str>,
        log: Rc<RefCell<Vec<String>>>,
    }

    impl DirectoryFlowSlots for Registry {
        type Registration = Guard;
        type Error = String;

        fn register_directory_flow(
            &mut self,
            hole: &'static str,
            _injected: &NativeFlowInjected,
        ) -> Result<Guard, String> {
            if self.fail_at == Some(hole) {
                return Err(format!("{hole} failed"));
            }
            if !self.occupied.borrow_mut().insert(hole) {
                return Err(format!("slot '{hole}' already has a registration"));
            }
            self.log.borrow_mut().push(format!("register:{hole}"));
            Ok(Guard {
                hole,
                occupied: self.occupied.clone(),
                log: self.log.clone(),
            })
        }
    }

    fn picker() -> NativeFlowInjected {
        NativeFlowInjected::ready(Ok(None))
    }

    #[test]
    fn installs_all_three_holes_and_withdraws_in_reverse_order() {
        let mut registry = Registry::default();
        let log = registry.log.clone();
        let set = install_directory_flows(&mut registry, &picker()).unwrap();
        assert_eq!(set.holes().collect::<Vec<_>>(), SLOTS);
        set.withdraw();
        let log = log.borrow();
        assert_eq!(
            log[0..3]
                .iter()
                .filter(|line| line.starts_with("register:"))
                .count(),
            3
        );
        assert_eq!(log[3], format!("dispose:{}", SLOTS[2]));
        assert_eq!(log[4], format!("dispose:{}", SLOTS[1]));
        assert_eq!(log[5], format!("dispose:{}", SLOTS[0]));
    }

    #[test]
    fn failure_rolls_back_every_earlier_hole() {
        let mut registry = Registry::default();
        registry.fail_at = Some(SLOTS[2]);
        let log = registry.log.clone();
        let error = install_directory_flows(&mut registry, &picker()).unwrap_err();
        assert_eq!(error, format!("{} failed", SLOTS[2]));
        assert_eq!(log.borrow()[2], format!("dispose:{}", SLOTS[1]));
        assert_eq!(log.borrow()[3], format!("dispose:{}", SLOTS[0]));
        assert!(!registry.occupied.borrow().contains(SLOTS[0]));
        assert!(!registry.occupied.borrow().contains(SLOTS[1]));
    }

    #[test]
    fn access_reinstalls_only_on_rising_answers() {
        let mut registry = Registry::default();
        let mut composition = AccessComposition::new(picker());
        assert_eq!(
            composition.set_access(false, &mut registry),
            Ok(AccessChange::Unchanged)
        );
        assert_eq!(
            composition.set_access(true, &mut registry),
            Ok(AccessChange::Installed)
        );
        assert_eq!(
            composition.set_access(true, &mut registry),
            Ok(AccessChange::Unchanged)
        );
        assert_eq!(composition.holes(), SLOTS);
        assert_eq!(
            composition.set_access(false, &mut registry),
            Ok(AccessChange::Withdrawn)
        );
        assert!(!composition.is_installed());
        assert_eq!(
            composition.set_access(true, &mut registry),
            Ok(AccessChange::Installed)
        );
    }

    #[test]
    fn installation_failure_retires_the_access_controller() {
        let mut registry = Registry::default();
        registry.fail_at = Some(SLOTS[0]);
        let mut composition = AccessComposition::new(picker());
        assert!(composition.set_access(true, &mut registry).is_err());
        assert!(composition.is_stopped());
        registry.fail_at = None;
        assert_eq!(
            composition.set_access(true, &mut registry),
            Ok(AccessChange::Unchanged)
        );
        assert!(!composition.is_installed());
    }

    #[test]
    fn desktop_bridge_wins_without_host_fallback() {
        let desktop_calls = Rc::new(std::cell::Cell::new(0));
        let host_calls = Rc::new(std::cell::Cell::new(0));
        let desktop_count = desktop_calls.clone();
        let host_count = host_calls.clone();
        let desktop = NativeFlowInjected::new(move || {
            desktop_count.set(desktop_count.get() + 1);
            async { Ok(None) }
        });
        let host = NativeFlowInjected::new(move || {
            host_count.set(host_count.get() + 1);
            async { Ok(None) }
        });
        let selected = select_picker(Some(desktop), host);
        dsh_prelude::futures::executor::block_on(selected.pick()).unwrap();
        assert_eq!(desktop_calls.get(), 1);
        assert_eq!(host_calls.get(), 0);
    }
}
