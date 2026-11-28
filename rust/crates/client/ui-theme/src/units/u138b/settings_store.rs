//! Appearance and font row stores ported from `settings-store.ts`: mirrors of
//! the theme service snapshot. The plugin's change listener is the only
//! writer; row components read through their store seat.

use crate::units::u138a::{FontFamilies, FontSizes, ThemePreference};

/// Store state mirrored from the theme snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppearanceRowState {
    /// Persisted preference (selection state reads this, never the resolved
    /// active theme).
    pub preference: ThemePreference,
    /// Service revision; -1 until first sync so revision 0 lands as a change.
    pub revision: i64,
}

impl Default for AppearanceRowState {
    fn default() -> Self {
        Self {
            preference: ThemePreference::System,
            revision: -1,
        }
    }
}

/// Appearance row store handle: a plain state cell with the declared `sync`
/// action as the complete write surface.
#[derive(Clone, Debug, Default)]
pub struct AppearanceRowStore {
    state: AppearanceRowState,
}

impl AppearanceRowStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> AppearanceRowState {
        self.state
    }

    /// `sync`: revision-guarded mirror write — stale or duplicate revisions
    /// drop out so no event ordering between registration and first render
    /// can resurrect an older snapshot.
    pub fn sync(&mut self, preference: ThemePreference, revision: i64) -> bool {
        if revision <= self.state.revision {
            return false;
        }
        self.state.preference = preference;
        self.state.revision = revision;
        true
    }
}

/// Store state mirrored from the theme snapshot's fonts (shared by the
/// font-size row and the font settings group).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontRowState {
    /// Persisted font sizes in px by role.
    pub font_sizes: FontSizes,
    /// Persisted normalized font lists by role.
    pub font_families: FontFamilies,
    /// Service revision; -1 until first sync so revision 0 lands as a change.
    pub revision: i64,
}

impl Default for FontRowState {
    fn default() -> Self {
        Self {
            font_sizes: FontSizes::default(),
            font_families: FontFamilies::default(),
            revision: -1,
        }
    }
}

/// Font rows store handle.
#[derive(Clone, Debug, Default)]
pub struct FontRowStore {
    state: FontRowState,
}

impl FontRowStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> &FontRowState {
        &self.state
    }

    /// `sync`: revision-guarded mirror write of the font settings.
    pub fn sync(
        &mut self,
        font_sizes: FontSizes,
        font_families: FontFamilies,
        revision: i64,
    ) -> bool {
        if revision <= self.state.revision {
            return false;
        }
        self.state.font_sizes = font_sizes;
        self.state.font_families = font_families;
        self.state.revision = revision;
        true
    }

    /// Mirror one theme snapshot, as the plugin's change listener does.
    pub fn sync_snapshot(&mut self, snapshot: &crate::units::u138a::ThemeSnapshot) -> bool {
        self.sync(
            snapshot.font_sizes,
            snapshot.font_families.clone(),
            snapshot.revision as i64,
        )
    }
}

impl AppearanceRowStore {
    /// Mirror one theme snapshot, as the plugin's change listener does.
    pub fn sync_snapshot(&mut self, snapshot: &crate::units::u138a::ThemeSnapshot) -> bool {
        self.sync(snapshot.preference, snapshot.revision as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u138a::FontRole;

    #[test]
    fn first_sync_lands_revision_zero() {
        let mut store = AppearanceRowStore::new();
        assert_eq!(store.state().revision, -1);
        assert!(store.sync(ThemePreference::Dark, 0));
        assert_eq!(store.state().preference, ThemePreference::Dark);
    }

    #[test]
    fn stale_and_duplicate_revisions_drop_out() {
        let mut store = AppearanceRowStore::new();
        assert!(store.sync(ThemePreference::Dark, 2));
        assert!(!store.sync(ThemePreference::Light, 2));
        assert!(!store.sync(ThemePreference::Light, 1));
        assert_eq!(store.state().preference, ThemePreference::Dark);
        assert!(store.sync(ThemePreference::Light, 3));
        assert_eq!(store.state().preference, ThemePreference::Light);
    }

    #[test]
    fn font_store_mirrors_sizes_and_families() {
        let mut store = FontRowStore::new();
        let sizes = FontSizes::default().with(FontRole::Text, 18);
        let families = FontFamilies::default();
        assert!(store.sync(sizes, families, 0));
        assert_eq!(store.state().font_sizes.get(FontRole::Text), 18);
        assert!(!store.sync(FontSizes::default(), FontFamilies::default(), 0));
    }
}
