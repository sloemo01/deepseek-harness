//! Creator action-card placement and command selection.

mod copy;
mod view;
pub use view::{CreatorCard, CreatorDetails, Preference};

pub const ACTION: &str = "create_personalized_page";
pub const LOCALE: &str = "creationRecommendations";
pub const INFO_DISMISSED_KEY: &str = "dsh.creation-recommendations.info-dismissed";
pub const CUSTOM_MAX_UTF16: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    RightSidebar,
    Page,
    LeftSidebar,
}

impl Slot {
    pub fn wire(self) -> &'static str {
        match self {
            Self::RightSidebar => "sidebar-right",
            Self::Page => "page",
            Self::LeftSidebar => "sidebar-left",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
    Slot(Slot),
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Dismissed,
    Creating,
    Installing,
    Cancelled,
    Installed,
    Kept,
    Removed,
    Failed,
    Interrupted,
    Unconfirmed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Create,
    Dismiss,
    Cancel,
    Undo,
    Restore,
}

impl Verb {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Dismiss => "dismiss",
            Self::Cancel => "cancel",
            Self::Undo => "undo",
            Self::Restore => "restore",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Placement {
    pub slot: Slot,
    pub custom_location: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    pub verb: Verb,
    pub placement: Option<Placement>,
    serial: u64,
}

pub struct Projection<'a> {
    pub phase: Option<Phase>,
    pub proposed_slot: Slot,
    pub applied_slot: Option<Slot>,
    pub applied_custom: Option<&'a str>,
}

impl Projection<'_> {
    pub fn offer(&self) -> bool {
        self.phase.is_none_or(|phase| {
            matches!(
                phase,
                Phase::Cancelled | Phase::Failed | Phase::Interrupted | Phase::Unconfirmed
            )
        })
    }
}

#[derive(Default)]
pub struct Form {
    selected: Option<Location>,
    custom: Option<String>,
    info: Option<bool>,
    pending: Option<(u64, Verb)>,
    serial: u64,
    error: Option<String>,
}

impl Form {
    pub fn select(&mut self, location: Location) {
        if self.pending.is_none() {
            self.selected = Some(location);
        }
    }
    pub fn set_custom(&mut self, custom: String) {
        if self.pending.is_none() {
            self.custom = Some(custom);
        }
    }
    pub fn pending(&self) -> Option<Verb> {
        self.pending.map(|(_, verb)| verb)
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn info_open(&self, projection: &Projection<'_>, dismissed: bool) -> bool {
        self.info
            .unwrap_or_else(|| projection.offer() && !dismissed)
    }

    pub fn toggle_info(&mut self, projection: &Projection<'_>, dismissed: &mut bool) {
        let open = self.info_open(projection, *dismissed);
        self.info = Some(!open);
        *dismissed |= open;
    }

    pub fn location(&self, projection: &Projection<'_>) -> Location {
        self.selected.unwrap_or_else(|| {
            projection
                .applied_custom
                .map_or(Location::Slot(self.slot(projection)), |_| Location::Custom)
        })
    }

    fn slot(&self, projection: &Projection<'_>) -> Slot {
        match self.selected {
            Some(Location::Slot(slot)) => slot,
            _ => projection.applied_slot.unwrap_or(projection.proposed_slot),
        }
    }

    pub fn begin(
        &mut self,
        projection: &Projection<'_>,
        verb: Verb,
        info_dismissed: &mut bool,
    ) -> Option<Command> {
        let allowed = match verb {
            Verb::Create | Verb::Dismiss => projection.offer(),
            Verb::Cancel => projection.phase == Some(Phase::Creating),
            Verb::Undo => matches!(projection.phase, Some(Phase::Installed | Phase::Kept)),
            Verb::Restore => projection.phase == Some(Phase::Removed),
        };
        if !allowed || self.pending.is_some() {
            return None;
        }
        let placement = if matches!(verb, Verb::Create | Verb::Dismiss) {
            let custom_location = if self.location(projection) == Location::Custom {
                let custom = self
                    .custom
                    .as_deref()
                    .or(projection.applied_custom)
                    .unwrap_or_default()
                    .trim();
                if verb == Verb::Create && custom.is_empty() {
                    return None;
                }
                Some(custom.to_owned())
            } else {
                None
            };
            self.info = Some(false);
            *info_dismissed = true;
            Some(Placement {
                slot: self.slot(projection),
                custom_location,
            })
        } else {
            None
        };
        self.serial += 1;
        self.pending = Some((self.serial, verb));
        self.error = None;
        Some(Command {
            verb,
            placement,
            serial: self.serial,
        })
    }

    pub fn settle(&mut self, command: Command, error: Option<String>) -> bool {
        if self.pending != Some((command.serial, command.verb)) {
            return false;
        }
        self.pending = None;
        self.error = error;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_creation_requires_text_and_preserves_the_default_slot_in_its_payload() {
        let mut projection = Projection {
            phase: None,
            proposed_slot: Slot::RightSidebar,
            applied_slot: None,
            applied_custom: None,
        };
        let mut form = Form::default();
        let mut dismissed = false;
        form.select(Location::Custom);
        assert!(form.info_open(&projection, dismissed));
        assert!(
            form.begin(&projection, Verb::Create, &mut dismissed)
                .is_none()
        );
        form.set_custom("  beside the editor  ".into());
        let command = form
            .begin(&projection, Verb::Create, &mut dismissed)
            .unwrap();
        assert_eq!(
            command.placement,
            Some(Placement {
                slot: Slot::RightSidebar,
                custom_location: Some("beside the editor".into())
            })
        );
        assert!(dismissed);
        assert!(
            form.begin(&projection, Verb::Dismiss, &mut dismissed)
                .is_none()
        );
        form.settle(command, Some("transport".into()));
        assert_eq!(form.error(), Some("transport"));
        projection.phase = Some(Phase::Installed);
        assert!(
            form.begin(&projection, Verb::Undo, &mut dismissed)
                .unwrap()
                .placement
                .is_none()
        );
    }
}
