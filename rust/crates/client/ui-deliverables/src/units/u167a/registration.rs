//! Plugin-composition facade mirroring `client/index.ts` without depending on
//! the unfinished conversation, slots, and sidebar crates.

use std::rc::Rc;

use crate::units::u167a::foundation::{Locale, gpui::App};

use super::{
    locales::{self, NS},
    review::{ReviewState, changes_review_title},
    turn::{ProducedPath, mention_target},
    wire,
};

/// The file-mention service face consumed by closing Markdown. The adapter owns
/// opening and context-menu gesture props; resolution semantics are exact here.
pub struct FileMentionResolution {
    pub path: String,
    pub label: String,
    pub title: String,
}

pub type OpenFile = Rc<dyn Fn(String)>;
pub type FileLabel = Rc<dyn Fn(&str) -> String>;

/// Resolve a Markdown inline-code token against the turn's deduplicated paths.
pub fn resolve_chat_file_mention(
    paths: &[String],
    operations: &[ProducedPath],
    value: &str,
    label: &FileLabel,
) -> Option<FileMentionResolution> {
    let path = mention_target(paths, operations, value)?;
    Some(FileMentionResolution {
        label: label(&path),
        title: path.clone(),
        path,
    })
}

/// Narrow registry seam replacing the four independent web registrations.
/// Implementations return disposers in registration order; dropping them removes
/// the contribution exactly as Cordis effects did.
pub trait DeliverablesRegistry {
    fn register_locale(
        &mut self,
        namespace: &'static str,
        lookup: fn(Locale, &str) -> Option<&'static str>,
    ) -> Box<dyn FnOnce()>;
    fn register_turn_tail(&mut self) -> Box<dyn FnOnce()>;
    fn register_present_tool_row(&mut self) -> Box<dyn FnOnce()>;
    fn register_review_tab_type(&mut self) -> Box<dyn FnOnce()>;
    fn register_review_tab_body(&mut self) -> Box<dyn FnOnce()>;
    fn provide_file_mentions(&mut self) -> Box<dyn FnOnce()>;
}

#[must_use]
pub struct Registration {
    disposers: Vec<Box<dyn FnOnce()>>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        while let Some(dispose) = self.disposers.pop() {
            dispose();
        }
    }
}

/// Install every deliverables contribution. The caller owns store/controller
/// lifetime and connection-reset forwarding because native executor wiring is
/// a cross-lane concern.
pub fn register(registry: &mut impl DeliverablesRegistry) -> Registration {
    Registration {
        disposers: vec![
            registry.register_locale(NS, locales::lookup),
            registry.register_turn_tail(),
            registry.register_present_tool_row(),
            registry.register_review_tab_type(),
            registry.register_review_tab_body(),
            registry.provide_file_mentions(),
        ],
    }
}

/// Registry-independent `changes-review` tab type behavior.
#[derive(Clone, Copy, Debug)]
pub struct ChangesReviewDefinition {
    pub locale: Locale,
}

impl ChangesReviewDefinition {
    pub const ID: &'static str = wire::CHANGES_REVIEW_ID;
    pub const KIND: &'static str = wire::CHANGES_REVIEW_KIND;
    pub const PATTERN: &'static str = "dsh-resource://changes-review/**";

    pub fn can_open(address: &str) -> bool {
        wire::parse_changes_review_address(address).is_some()
    }

    pub fn title(&self, address: &str) -> String {
        changes_review_title(self.locale, address)
    }
}

/// Review viewing-state factory; exclusive-store minting belongs to the adapter.
pub fn create_review_state() -> ReviewState {
    ReviewState::default()
}

/// Hook point matching `connection/reset`: native composition calls these
/// together before replacing the authenticated transport.
pub fn reset_connection(
    summaries: &super::host::ChangesSummaryStore,
    diffs: &super::host::ChangesDiffStore,
    opener: &super::host::PresentedOpenController,
) {
    opener.reset_host();
    summaries.reset();
    diffs.reset();
}

/// Initialize this unit's scoped theme/locale foundation in applications that
/// do not yet have the shared `dsh-ui-prelude` asset pipeline.
pub fn init_foundation(cx: &mut App, appearance: super::foundation::Appearance, locale: Locale) {
    super::foundation::init(cx, appearance, locale);
}
