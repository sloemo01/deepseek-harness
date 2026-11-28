//! Attachment drop intake and preview state for the conversation adapter.

mod copy;
mod view;
pub use view::{Attachment, AttachmentEvent, AttachmentView, Presentation, Upload};

pub const COMPOSER_SLOT: &str = "conversation.input.attachments";
pub const IMAGE_FACTORY: &str = "conversation.images.content";
pub const IMAGE_SLOTS: [&str; 4] = [
    "conversation.chat.message.images",
    "conversation.chat.user.images",
    "conversation.trajectory.images",
    "tool.call.images",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Unrelated,
    ExternalFiles,
    InternalImage,
}

impl Drag {
    fn recognized(self, over_composer: bool) -> bool {
        match self {
            Self::Unrelated => false,
            Self::ExternalFiles => true,
            Self::InternalImage => over_composer,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Dropped<T> {
    pub item: T,
    pub directory: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Intake<T> {
    Ignore,
    Handled(Vec<Dropped<T>>),
}

#[derive(Default)]
pub struct Surface {
    drag_depth: usize,
    overlay: bool,
    preview: Option<String>,
}

impl Surface {
    pub fn enter(&mut self, drag: Drag, over_composer: bool) -> bool {
        if !drag.recognized(over_composer) {
            return false;
        }
        self.drag_depth += 1;
        self.overlay |= drag == Drag::ExternalFiles;
        true
    }

    pub fn leave(&mut self, drag: Drag, over_composer: bool, left_window: bool) {
        if drag.recognized(over_composer) {
            self.drag_depth = self.drag_depth.saturating_sub(1);
            if self.drag_depth == 0 || left_window {
                self.reset_drag();
            }
        }
    }

    pub fn reset_drag(&mut self) {
        self.drag_depth = 0;
        self.overlay = false;
    }

    pub fn overlay(&self) -> bool {
        self.overlay
    }

    pub fn intake<T>(
        &mut self,
        drag: Drag,
        over_composer: bool,
        can_accept: bool,
        external: Vec<Dropped<T>>,
        internal: Option<T>,
    ) -> Intake<T> {
        if !drag.recognized(over_composer) {
            return Intake::Ignore;
        }
        self.reset_drag();
        if !can_accept {
            return Intake::Handled(Vec::new());
        }
        let files = if drag == Drag::InternalImage {
            internal.map_or(external, |item| {
                vec![Dropped {
                    item,
                    directory: false,
                }]
            })
        } else {
            external
        };
        Intake::Handled(files)
    }

    pub fn open_preview(&mut self, id: String) {
        self.preview = Some(id);
    }
    pub fn close_preview(&mut self) {
        self.preview = None;
    }
    pub fn preview(&self) -> Option<&str> {
        self.preview.as_deref()
    }
    pub fn reconcile_preview<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        if let Some(current) = self.preview()
            && !ids.into_iter().any(|id| id == current)
        {
            self.close_preview();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_external_drags_keep_the_overlay_and_preserve_directory_metadata() {
        let mut surface = Surface::default();
        surface.enter(Drag::ExternalFiles, false);
        surface.enter(Drag::ExternalFiles, true);
        surface.leave(Drag::ExternalFiles, true, false);
        assert!(surface.overlay());
        let directory = Dropped {
            item: "folder",
            directory: true,
        };
        assert_eq!(
            surface.intake(
                Drag::ExternalFiles,
                true,
                true,
                vec![Dropped {
                    item: "folder",
                    directory: true
                }],
                None
            ),
            Intake::Handled(vec![directory])
        );
        assert!(!surface.overlay());
    }

    #[test]
    fn an_internal_image_only_drops_at_the_composer_and_removed_previews_close() {
        let mut surface = Surface::default();
        assert!(!surface.enter(Drag::InternalImage, false));
        assert_eq!(
            surface.intake(Drag::InternalImage, false, true, vec![], Some("image")),
            Intake::Ignore
        );
        surface.enter(Drag::InternalImage, true);
        assert!(!surface.overlay());
        assert_eq!(
            surface.intake(Drag::InternalImage, true, true, vec![], Some("image")),
            Intake::Handled(vec![Dropped {
                item: "image",
                directory: false
            }])
        );
        surface.open_preview("image".into());
        surface.reconcile_preview(["other"]);
        assert_eq!(surface.preview(), None);
    }
}
