//! Migration unit `u151b`: the Plugins manager page composition
//! (`packages/client/ui-plugin-manager/src/client/PluginManagerPage.tsx`).
//!
//! - [`logic`]: platform-neutral derivations of the oracle page — ordering,
//!   status, copy-key selection, install sentences — reusable by any UI
//!   toolkit.
//! - [`artwork`]: the fixed-palette plugin artwork glyphs, painted through
//!   GPUI paths with exact colors.
//! - [`copy`]: the translate-function binding and the Versions/Update copy
//!   bridge.
//! - [`gestures`]: the typed user-gesture surface the integrator reduces.
//! - [`widgets`]: the page's small GPUI primitives.
//! - [`view`]: the render adapter — cards, detail pages, dialogs, and the
//!   page root.
//! - [`convert`]: wire-state conversions feeding the shared Versions/Update
//!   presentation (`u153c`).
//!
//! Cross-lane facades: [`view::PageSlots`] is the narrow seam for the slot
//! registry the composition root owns; the integrator reduces
//! [`gestures::Gesture`] into `Manager` actions, navigation writes, and
//! [`view::Transient`] mutations, and owns toast timing
//! ([`logic::toast_hold_ms`] gives the exact hold).

pub mod artwork;
pub mod convert;
pub mod copy;
pub mod gestures;
pub mod logic;
pub mod view;
pub mod widgets;
