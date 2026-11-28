//! Client-facing registry of lens descriptions and line-annotation sources.
use super::annotations::ForgeLineAnnotation;
use super::changes_address::{ChangesTarget, changes_address, parse_changes_address};
use crate::units::u044::types::{ForgeExtensionState, ForgeLensId};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct ForgeLensDescription {
    pub id: ForgeLensId,
    pub title: String,
    pub order: i32,
}
#[derive(Clone, Debug)]
pub struct ForgeAnnotationSource {
    pub id: String,
    pub order: i32,
}
pub trait OrderedEntry {
    fn id(&self) -> &str;
    fn order(&self) -> i32;
    fn what() -> &'static str;
}
impl OrderedEntry for ForgeLensDescription {
    fn id(&self) -> &str {
        &self.id
    }
    fn order(&self) -> i32 {
        self.order
    }
    fn what() -> &'static str {
        "lens description"
    }
}
impl OrderedEntry for ForgeAnnotationSource {
    fn id(&self) -> &str {
        &self.id
    }
    fn order(&self) -> i32 {
        self.order
    }
    fn what() -> &'static str {
        "annotation source"
    }
}

#[derive(Clone, Debug)]
pub struct OrderedEntries<T> {
    entries: Vec<T>,
}
impl<T> Default for OrderedEntries<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}
impl<T: Clone + OrderedEntry> OrderedEntries<T> {
    pub fn snapshot(&self) -> &[T] {
        &self.entries
    }
    pub fn add(&mut self, entry: T) -> Result<(), String> {
        if self.entries.iter().any(|x| x.id() == entry.id()) {
            return Err(format!(
                "forge-panel: a {} {:?} is already registered",
                T::what(),
                entry.id()
            ));
        }
        self.entries.push(entry);
        self.entries.sort_by_key(|x| x.order());
        Ok(())
    }
    pub fn remove(&mut self, id: &str) -> bool {
        let n = self.entries.len();
        self.entries.retain(|x| x.id() != id);
        self.entries.len() != n
    }
}

/// Native equivalent of the `ctx.forgeChanges` face for client plugins.
pub struct ForgeChangesService {
    pub lenses: OrderedEntries<ForgeLensDescription>,
    pub annotation_sources: OrderedEntries<ForgeAnnotationSource>,
    pub extensions: Option<ForgeExtensionState>,
    pub kinds_changes: String,
}
impl ForgeChangesService {
    pub fn new(kinds_changes: impl Into<String>) -> Self {
        Self {
            lenses: OrderedEntries::default(),
            annotation_sources: OrderedEntries::default(),
            extensions: None,
            kinds_changes: kinds_changes.into(),
        }
    }
    pub fn address(&self, target: &ChangesTarget) -> String {
        changes_address(target)
    }
    pub fn parse_address(&self, address: &str) -> Option<ChangesTarget> {
        parse_changes_address(address)
    }
    pub fn register_lens(&mut self, description: ForgeLensDescription) -> Result<(), String> {
        self.lenses.add(description)
    }
    pub fn register_annotation_source(
        &mut self,
        source: ForgeAnnotationSource,
    ) -> Result<(), String> {
        self.annotation_sources.add(source)
    }
}
pub type AnnotationValues = HashMap<String, Vec<ForgeLineAnnotation>>;
