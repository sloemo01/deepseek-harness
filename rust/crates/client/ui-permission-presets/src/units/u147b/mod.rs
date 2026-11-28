//! Permission preset catalog, presentation, and selection gates.

pub mod copy;
mod view;
pub use view::{Picker, Surface};

pub const FULL_ACCESS: &str = "danger-full-access";
pub const AUTO_REVIEW: &str = "auto";
pub const SETTINGS_NAMESPACE: &str = "permission";
pub const DEFAULT_PRESET_FIELD: &str = "defaultPreset";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub value: String,
    pub name: String,
    pub description: Option<String>,
}

impl Preset {
    pub fn label(&self, translate: impl FnOnce(&str) -> Option<String>) -> String {
        let built_in = match self.value.as_str() {
            "read-only" => Some(("preset.readOnly", "Read Only")),
            "workspace-write" => Some(("preset.workspaceWrite", "Workspace Write")),
            FULL_ACCESS => Some(("preset.fullAccess", "Full access")),
            _ => None,
        };
        if let Some((key, english)) = built_in
            && (self.name == self.value || self.name == english)
        {
            return translate(key).unwrap_or_else(|| english.into());
        }
        if !self.name.split('-').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        }) {
            return self.name.clone();
        }
        self.name
            .split('-')
            .map(|word| {
                let mut label = word.to_owned();
                label[..1].make_ascii_uppercase();
                label
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalog {
    pub session_options: Vec<Preset>,
    pub default_options: Vec<Preset>,
    pub default_preset: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Read {
    generation: u64,
    epoch: u64,
}

pub struct Directory<E> {
    generation: Option<u64>,
    initialized: bool,
    disposed: bool,
    epoch: u64,
    invalidations: u64,
    pending: Option<Read>,
    value: Option<Catalog>,
    failure: Option<E>,
}

impl<E> Default for Directory<E> {
    fn default() -> Self {
        Self {
            generation: None,
            initialized: false,
            disposed: false,
            epoch: 0,
            invalidations: 0,
            pending: None,
            value: None,
            failure: None,
        }
    }
}

impl<E> Directory<E> {
    pub fn value(&self) -> Option<&Catalog> {
        self.value.as_ref()
    }
    pub fn failure(&self) -> Option<&E> {
        self.failure.as_ref()
    }
    pub fn invalidations(&self) -> u64 {
        self.invalidations
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn connect(&mut self, generation: Option<u64>) -> Option<Read> {
        if self.disposed || (self.initialized && self.generation == generation) {
            return None;
        }
        if self.initialized {
            self.invalidations += 1;
        }
        self.initialized = true;
        self.generation = generation;
        self.pending = None;
        self.value = None;
        self.failure = None;
        self.refresh()
    }

    pub fn changed(&mut self) -> Option<Read> {
        if self.disposed {
            return None;
        }
        self.invalidations += 1;
        self.refresh()
    }

    pub fn refresh(&mut self) -> Option<Read> {
        if self.disposed {
            return None;
        }
        let generation = self.generation?;
        self.epoch += 1;
        let read = Read {
            generation,
            epoch: self.epoch,
        };
        self.pending = Some(read);
        self.failure = None;
        Some(read)
    }

    pub fn settle(&mut self, read: Read, result: Result<Catalog, E>) -> bool {
        if self.pending != Some(read) {
            return false;
        }
        self.pending = None;
        match result {
            Ok(value) => self.value = Some(value),
            Err(error) => {
                self.value = None;
                self.failure = Some(error);
            }
        }
        true
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
        self.pending = None;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    FullAccess,
    AutoReview,
}

impl Gate {
    pub fn translation_prefix(self) -> &'static str {
        match self {
            Self::FullAccess => "confirm",
            Self::AutoReview => "auto.confirm",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Unchanged,
    Confirm(Gate),
    Submit,
}

pub struct Choices<'a> {
    current: &'a str,
    options: &'a [Preset],
    revision: Option<u64>,
    writable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefaultNotAdvertised;

impl Catalog {
    pub fn session<'a>(&'a self, current: &'a str, locked: bool) -> Choices<'a> {
        Choices {
            current,
            options: &self.session_options,
            revision: None,
            writable: !locked,
        }
    }

    pub fn default_choices<'a>(
        &'a self,
        configured: Option<&'a str>,
        revision: u64,
        writable: bool,
    ) -> Result<Choices<'a>, DefaultNotAdvertised> {
        let current = configured.unwrap_or(&self.default_preset);
        if !self
            .default_options
            .iter()
            .any(|preset| preset.value == current)
        {
            return Err(DefaultNotAdvertised);
        }
        Ok(Choices {
            current,
            options: &self.default_options,
            revision: Some(revision),
            writable,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutation {
    pub preset: String,
    pub settings_revision: Option<u64>,
}

impl<'a> Choices<'a> {
    pub fn current(&self) -> &'a str {
        self.current
    }
    pub fn options(&self) -> &'a [Preset] {
        self.options
    }

    pub fn choose(&self, value: &str) -> Choice {
        if !self.writable
            || self.current == value
            || !self.options.iter().any(|preset| preset.value == value)
        {
            return Choice::Unchanged;
        }
        match value {
            FULL_ACCESS => Choice::Confirm(Gate::FullAccess),
            AUTO_REVIEW if self.revision.is_none() => Choice::Confirm(Gate::AutoReview),
            _ => Choice::Submit,
        }
    }

    pub fn mutation(&self, value: &str, acknowledged: Option<Gate>) -> Option<Mutation> {
        match self.choose(value) {
            Choice::Unchanged => return None,
            Choice::Confirm(gate) if Some(gate) != acknowledged => return None,
            _ => {}
        }
        Some(Mutation {
            preset: value.into(),
            settings_revision: self.revision,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Catalog {
        let preset = |value: &str| Preset {
            value: value.into(),
            name: value.into(),
            description: None,
        };
        let default_options = vec![preset("read-only"), preset(FULL_ACCESS)];
        let mut session_options = default_options.clone();
        session_options.push(preset(AUTO_REVIEW));
        Catalog {
            session_options,
            default_options,
            default_preset: "read-only".into(),
        }
    }

    #[test]
    fn reconnect_clears_choices_and_rejects_superseded_results() {
        let mut directory = Directory::<&str>::default();
        let first = directory.connect(Some(1)).unwrap();
        assert!(directory.settle(first, Ok(catalog())));
        let refresh = directory.changed().unwrap();
        assert!(directory.value().is_some());
        let replacement = directory.connect(Some(2)).unwrap();
        assert_eq!(directory.invalidations(), 2);
        assert!(directory.value().is_none());
        assert!(!directory.settle(refresh, Ok(catalog())));
        assert!(directory.settle(replacement, Err("lost")));
        assert_eq!(directory.failure(), Some(&"lost"));
    }

    #[test]
    fn confirmation_and_revision_follow_the_active_surface() {
        let catalog = catalog();
        let settings = catalog.default_choices(None, 17, true).unwrap();
        assert_eq!(
            settings.options()[0].label(|_| Some("仅可查看".into())),
            "仅可查看"
        );
        assert_eq!(settings.choose(AUTO_REVIEW), Choice::Unchanged);
        assert!(settings.mutation(FULL_ACCESS, None).is_none());
        assert_eq!(
            settings
                .mutation(FULL_ACCESS, Some(Gate::FullAccess))
                .unwrap()
                .settings_revision,
            Some(17)
        );
        let session = catalog.session("read-only", false);
        assert_eq!(
            session.choose(AUTO_REVIEW),
            Choice::Confirm(Gate::AutoReview)
        );
        assert!(
            session
                .mutation(AUTO_REVIEW, Some(Gate::FullAccess))
                .is_none()
        );
        assert!(
            catalog
                .session("read-only", true)
                .mutation(FULL_ACCESS, Some(Gate::FullAccess))
                .is_none()
        );
    }
}
