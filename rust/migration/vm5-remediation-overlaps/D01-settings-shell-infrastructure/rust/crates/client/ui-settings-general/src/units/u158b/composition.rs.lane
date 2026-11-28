//! Dynamic Settings section composition.
//!
//! This registry is the native counterpart of the `settings.section` list slot:
//! feature crates contribute one stable id, an order, a locale-following label,
//! an optional icon treatment, and the factory that renders their page. The
//! shell owns only ordering, fallback, and invocation; it never hard-codes the
//! product roster.

use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use dsh_ui_prelude::gpui::{AnyElement, Context, Window};
use dsh_ui_prelude::{Locale, icon};

use super::super::u158a::nav_icon_glyph;

/// Renderer-owned input passed through the shell boundary. Implementations are
/// type-erased because each feature page owns a different controller type; the
/// registering composition knows its concrete host and downcasts it there.
pub type SettingsSectionHost = dyn Any;
/// GPUI context face passed beside the host. Factories downcast this to the
/// concrete `gpui::Context<T>` used by the composing application.
pub type SettingsSectionCx = dyn Any;

/// Render one registered section body.
pub type SettingsSectionFactory =
    Rc<dyn Fn(&mut SettingsSectionHost, &mut Window, &mut SettingsSectionCx) -> AnyElement>;

/// A section label resolved for every render. Static strings and localized
/// closures occupy the same contribution slot, matching slot label resolution.
#[derive(Clone)]
pub enum SettingsSectionLabel {
    Static(&'static str),
    Owned(String),
    Localized(Rc<dyn Fn(Locale) -> String>),
}

impl SettingsSectionLabel {
    pub fn resolve(&self, locale: Locale) -> String {
        match self {
            Self::Static(label) => (*label).to_owned(),
            Self::Owned(label) => label.clone(),
            Self::Localized(resolve) => resolve(locale),
        }
    }
}

impl From<&'static str> for SettingsSectionLabel {
    fn from(value: &'static str) -> Self {
        Self::Static(value)
    }
}

impl From<String> for SettingsSectionLabel {
    fn from(value: String) -> Self {
        Self::Owned(value)
    }
}

/// Optional feature-owned icon override. The shell falls back to its known-id
/// glyph map and then the settings gear when no contribution supplies one.
#[derive(Clone)]
pub enum SettingsSectionIcon {
    Glyph(&'static str),
    Dynamic(Rc<dyn Fn(bool) -> &'static str>),
}

impl SettingsSectionIcon {
    pub fn resolve(&self, active: bool) -> &'static str {
        match self {
            Self::Glyph(glyph) => glyph,
            Self::Dynamic(resolve) => resolve(active),
        }
    }
}

/// One `settings.section` contribution. `order` and `label` use the list-slot
/// defaults (0 and empty) when omitted.
pub struct SettingsSectionContribution {
    pub id: String,
    pub order: Option<i32>,
    pub label: Option<SettingsSectionLabel>,
    pub icon: Option<SettingsSectionIcon>,
    pub factory: SettingsSectionFactory,
}

impl SettingsSectionContribution {
    pub fn new(
        id: impl Into<String>,
        order: i32,
        label: impl Into<SettingsSectionLabel>,
        factory: SettingsSectionFactory,
    ) -> Self {
        Self {
            id: id.into(),
            order: Some(order),
            label: Some(label.into()),
            icon: None,
            factory,
        }
    }

    pub fn bare(id: impl Into<String>, factory: SettingsSectionFactory) -> Self {
        Self {
            id: id.into(),
            order: None,
            label: None,
            icon: None,
            factory,
        }
    }

    pub fn icon(mut self, icon: SettingsSectionIcon) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// Projected navigation row. Equality is structural because rows cross into
/// render code as ordinary data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposedSettingsSectionRow {
    pub id: String,
    pub order: i32,
    pub label: String,
    pub icon: Option<&'static str>,
}

struct StoredContribution {
    id: String,
    order: i32,
    label: Option<SettingsSectionLabel>,
    icon: Option<SettingsSectionIcon>,
    factory: SettingsSectionFactory,
    sequence: u64,
}

#[derive(Default)]
struct RegistryInner {
    entries: BTreeMap<u64, StoredContribution>,
    ids: BTreeMap<String, u64>,
    listeners: BTreeMap<u64, Rc<dyn Fn()>>,
    version: u64,
    next_entry: u64,
    next_listener: u64,
    next_sequence: u64,
    row_cache: Option<(u64, Locale, Rc<Vec<ComposedSettingsSectionRow>>)>,
}

impl RegistryInner {
    fn bump_locked(&mut self) {
        self.version += 1;
        self.row_cache = None;
    }
}

/// Foreground-owned dynamic section ledger. Clones share one registry.
#[derive(Clone)]
pub struct SettingsSectionRegistry {
    inner: Rc<RefCell<RegistryInner>>,
}

impl Default for SettingsSectionRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SettingsSectionRegistry {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(RegistryInner::default())),
        }
    }

    /// Register one section. Re-registering the same id replaces the earlier
    /// contribution, mirroring a feature rebuilding its localized registration.
    pub fn register(
        &self,
        contribution: SettingsSectionContribution,
    ) -> SettingsSectionRegistration {
        if contribution.id.is_empty() {
            panic!("settings section id must not be empty");
        }
        let (entry_id, sequence) = {
            let mut inner = self.inner.borrow_mut();
            if let Some(existing) = inner.ids.get(&contribution.id).copied() {
                inner.entries.remove(&existing);
            }
            inner.next_entry += 1;
            inner.next_sequence += 1;
            let entry_id = inner.next_entry;
            let sequence = inner.next_sequence;
            inner.ids.insert(contribution.id.clone(), entry_id);
            inner.entries.insert(
                entry_id,
                StoredContribution {
                    id: contribution.id,
                    order: contribution.order.unwrap_or(0),
                    label: contribution.label,
                    icon: contribution.icon,
                    factory: contribution.factory,
                    sequence,
                },
            );
            inner.bump_locked();
            (entry_id, sequence)
        };
        self.notify();
        SettingsSectionRegistration {
            registry: Rc::downgrade(&self.inner),
            entry_id,
            sequence,
        }
    }

    fn unregister(&self, entry_id: u64, sequence: u64) {
        let removed = {
            let mut inner = self.inner.borrow_mut();
            let matches = inner
                .entries
                .get(&entry_id)
                .is_some_and(|entry| entry.sequence == sequence);
            if matches {
                if let Some(entry) = inner.entries.remove(&entry_id) {
                    inner.ids.remove(&entry.id);
                }
                inner.bump_locked();
                true
            } else {
                false
            }
        };
        if removed {
            self.notify();
        }
    }

    /// Current monotonic ledger version.
    pub fn version(&self) -> u64 {
        self.inner.borrow().version
    }

    /// Ordered rows for one locale. The snapshot is reference-stable until the
    /// ledger or locale key changes, preserving the observable projection contract.
    pub fn rows(&self, locale: Locale) -> Rc<Vec<ComposedSettingsSectionRow>> {
        {
            let inner = self.inner.borrow();
            if let Some((version, cached_locale, rows)) = &inner.row_cache
                && *version == inner.version
                && *cached_locale == locale
            {
                return rows.clone();
            }
        }
        let rows = {
            let inner = self.inner.borrow();
            let mut entries: Vec<_> = inner.entries.values().collect();
            entries.sort_by_key(|entry| (entry.order, entry.sequence));
            Rc::new(
                entries
                    .into_iter()
                    .map(|entry| ComposedSettingsSectionRow {
                        id: entry.id.clone(),
                        order: entry.order,
                        label: entry
                            .label
                            .as_ref()
                            .map(|label| label.resolve(locale))
                            .unwrap_or_default(),
                        icon: entry.icon.clone().map(|icon| icon.resolve(false)),
                    })
                    .collect::<Vec<_>>(),
            )
        };
        let version = self.inner.borrow().version;
        self.inner.borrow_mut().row_cache = Some((version, locale, rows.clone()));
        rows
    }

    /// Resolve the glyph for one navigation cell. Feature icons win; known-id
    /// shell icons and then the gear fallback mirror the oracle renderer.
    pub fn icon_glyph(&self, id: &str, active: bool) -> &'static str {
        let inner = self.inner.borrow();
        inner
            .ids
            .get(id)
            .and_then(|entry_id| inner.entries.get(entry_id))
            .and_then(|entry| entry.icon.as_ref())
            .map(|icon| icon.resolve(active))
            .unwrap_or_else(|| nav_icon_glyph(id))
    }

    /// Render one contribution. A missing or unregistered id is an empty hole,
    /// never a shell-owned substitute page.
    pub fn render(
        &self,
        id: &str,
        host: &mut SettingsSectionHost,
        window: &mut Window,
        cx: &mut SettingsSectionCx,
    ) -> Option<AnyElement> {
        let factory = {
            let inner = self.inner.borrow();
            inner
                .ids
                .get(id)
                .and_then(|entry_id| inner.entries.get(entry_id))
                .map(|entry| entry.factory.clone())
        }?;
        Some(factory(host, window, cx))
    }

    /// Render through GPUI's typed entity context. GPUI context references carry
    /// a borrow lifetime, while the feature-factory boundary is type-erased. The
    /// lifetime is erased only for the synchronous factory call; factories must
    /// not retain the reference, and all registered factories in the shell are
    /// immediate render callbacks.
    pub fn render_in_context<T: 'static>(
        &self,
        id: &str,
        host: &mut T,
        window: &mut Window,
        cx: &mut Context<'_, T>,
    ) -> Option<AnyElement> {
        let cx = unsafe { &mut *(cx as *mut Context<'_, T> as *mut Context<'static, T>) };
        self.render(id, host, window, cx)
    }

    /// Subscribe to ledger mutations. The returned handle owns the subscription.
    pub fn subscribe(&self, listener: Rc<dyn Fn()>) -> SettingsSectionSubscription {
        let id = {
            let mut inner = self.inner.borrow_mut();
            inner.next_listener += 1;
            let id = inner.next_listener;
            inner.listeners.insert(id, listener);
            id
        };
        SettingsSectionSubscription {
            registry: Rc::downgrade(&self.inner),
            id,
        }
    }

    fn notify(&self) {
        let listeners: Vec<_> = self.inner.borrow().listeners.values().cloned().collect();
        for listener in listeners {
            listener();
        }
    }
}

/// Live registration identity. Dropping it removes exactly the contribution it
/// registered; stale handles from replaced registrations are inert.
#[must_use = "dropping this handle unregisters the settings section"]
pub struct SettingsSectionRegistration {
    registry: Weak<RefCell<RegistryInner>>,
    entry_id: u64,
    sequence: u64,
}

impl Drop for SettingsSectionRegistration {
    fn drop(&mut self) {
        if let Some(inner) = self.registry.upgrade() {
            SettingsSectionRegistry { inner }.unregister(self.entry_id, self.sequence);
        }
    }
}

/// Live ledger subscription.
#[must_use = "dropping this handle ends the settings-section subscription"]
pub struct SettingsSectionSubscription {
    registry: Weak<RefCell<RegistryInner>>,
    id: u64,
}

impl Drop for SettingsSectionSubscription {
    fn drop(&mut self) {
        if let Some(inner) = self.registry.upgrade() {
            inner.borrow_mut().listeners.remove(&self.id);
        }
    }
}

/// Render a section icon through the shared GPUI asset adapter.
pub fn render_section_icon(
    registry: &SettingsSectionRegistry,
    id: &str,
    active: bool,
    size: f32,
    color: dsh_ui_prelude::gpui::Hsla,
) -> impl dsh_ui_prelude::gpui::IntoElement {
    icon(registry.icon_glyph(id, active))
        .size(size)
        .color(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unused_factory() -> SettingsSectionFactory {
        Rc::new(|_, _, _| panic!("test factory is metadata-only"))
    }

    #[test]
    fn rows_are_ordered_dynamic_and_use_slot_defaults() {
        let registry = SettingsSectionRegistry::new();
        let z = registry.register(SettingsSectionContribution::new(
            "z",
            1_000,
            "Z",
            unused_factory(),
        ));
        let a = registry.register(SettingsSectionContribution::bare("a", unused_factory()));
        let rows = registry.rows(Locale::En);
        assert_eq!(
            rows.last()
                .map(|row| (row.id.as_str(), row.order, row.label.as_str())),
            Some(("z", 1000, "Z"))
        );
        assert!(
            rows.iter()
                .any(|row| row.id == "a" && row.order == 0 && row.label.is_empty())
        );
        let cached = registry.rows(Locale::En);
        assert!(Rc::ptr_eq(&rows, &cached));
        drop(z);
        drop(a);
        assert!(registry.rows(Locale::En).is_empty());
    }

    #[test]
    fn replacement_is_not_removed_by_the_stale_handle() {
        let registry = SettingsSectionRegistry::new();
        let stale = registry.register(SettingsSectionContribution::new(
            "general",
            0,
            "Old",
            unused_factory(),
        ));
        let current = registry.register(SettingsSectionContribution::new(
            "general",
            0,
            "New",
            unused_factory(),
        ));
        drop(stale);
        assert_eq!(registry.rows(Locale::En)[0].label, "New");
        drop(current);
        assert!(registry.rows(Locale::En).is_empty());
    }

    #[test]
    fn contributed_icons_win_and_unknown_ids_use_the_shell_fallback() {
        let registry = SettingsSectionRegistry::new();
        let _registration = registry.register(
            SettingsSectionContribution::new("custom", 0, "Custom", unused_factory())
                .icon(SettingsSectionIcon::Glyph("archive-outline")),
        );
        assert_eq!(registry.icon_glyph("custom", false), "archive-outline");
        assert_eq!(
            registry.icon_glyph("remote-connection", false),
            "remote-connection-outline"
        );
        assert_eq!(
            registry.icon_glyph("never-heard-of-it", false),
            "settings-outline"
        );
    }
}
