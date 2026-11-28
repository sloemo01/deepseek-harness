//! Gesture surface of the Plugins page: every user interaction the oracle
//! wires to props becomes one typed gesture the integrator reduces into
//! manager [`Action`]s, navigation writes, or transient view state.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{App, Window};

use super::super::u153b::{
    effects::Action, navigation::View, protocol::EntryId, state::RegistryChoice,
};

/// One user gesture anywhere on the page.
///
/// Variants mirror the oracle's prop callbacks one-to-one; the integrator
/// owns the reduction (most `Act` variants map onto `Manager::act` with the
/// same payload, navigation variants write the navigation store, and the
/// transient variants flip view-local state the oracle keeps in React).
#[derive(Clone, Debug)]
pub enum Gesture {
    /// A gesture the manager reducer owns verbatim (`props.*` in the oracle).
    Act(Action),
    /// `setView(...)` on the navigation store.
    SetView(View),
    /// `setTab(...)` on the navigation store.
    SetTab(String),
    /// Local activation highlight (`setActivation`).
    SetActivation(Option<String>),
    /// Fold/unfold the install guide (`setGuideOpen`).
    ToggleGuide,
    /// Enable a bundle and remember it for the activation slot
    /// (`setBundleEnabled` in the oracle).
    SetBundleEnabled { name: String, enabled: bool },
    /// Toggle one row through its live entry (`setRowEnabled`).
    SetRowEnabled { entry: EntryId, enabled: bool },
    /// Choose a registry, keeping a custom draft (`onChooseRegistry`).
    ChooseRegistry(RegistryChoice),
    /// Type into the custom registry field.
    EditCustomRegistry(String),
    /// Type into the rows filter of a package detail.
    EditRowFilter(String),
    /// Dismiss the add-plugin menu.
    DismissAddMenu,
    /// Toggle the add-plugin menu.
    ToggleAddMenu,
    /// Edit the install spec field (`onEditSpec`).
    EditSpec(String),
    /// Fold/unfold the versions disclosure of the open package detail.
    ToggleVersionsDisclosure,
    /// Show/hide prerelease versions inside the disclosure.
    ToggleVersionsPrereleases,
}

/// Dispatch channel every render function shares.
pub type Dispatch = Rc<dyn Fn(Gesture, &mut Window, &mut App)>;

/// Convenience: dispatch a plain manager action.
pub fn act(dispatch: &Dispatch, action: Action, window: &mut Window, cx: &mut App) {
    dispatch(Gesture::Act(action), window, cx);
}
