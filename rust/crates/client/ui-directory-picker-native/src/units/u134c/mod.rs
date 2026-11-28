//! Single-directory native picker.

use std::{path::PathBuf, rc::Rc};

use dsh_ui_prelude::gpui::{App, PathPromptOptions, SharedString};

pub const ACCESS_ENDPOINT: &str = "directoryPicker/pick";
pub const SLOTS: [&str; 3] = [
    "conversation.hero.workspace.directoryFlow",
    "sidebar.workspaces.directoryFlow",
    "workspace.picker.directoryFlow",
];

pub fn pick_local(
    cx: &App,
    prompt: Option<SharedString>,
) -> impl Future<Output = Result<Option<PathBuf>, String>> + use<> {
    let reply = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt,
    });
    async move {
        reply
            .await
            .map_err(|error| error.to_string())?
            .map(|paths| paths.and_then(|paths| paths.into_iter().next()))
            .map_err(|error| error.to_string())
    }
}

pub struct Request(Rc<()>);

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Picked(PathBuf),
    Cancelled,
    Failed(String),
}

#[derive(Default)]
pub struct Flow {
    armed: bool,
    pending: Vec<Rc<()>>,
}

impl Flow {
    pub fn update(&mut self, open: bool) -> Option<Request> {
        if !open {
            self.armed = false;
            return None;
        }
        if self.armed {
            return None;
        }
        self.armed = true;
        let request = Rc::new(());
        self.pending.push(request.clone());
        Some(Request(request))
    }

    pub fn settle(
        &mut self,
        request: Request,
        result: Result<Option<PathBuf>, String>,
    ) -> Option<Outcome> {
        let index = self
            .pending
            .iter()
            .position(|pending| Rc::ptr_eq(pending, &request.0))?;
        self.pending.swap_remove(index);
        Some(match result {
            Ok(Some(path)) => Outcome::Picked(path),
            Ok(None) => Outcome::Cancelled,
            Err(error) => Outcome::Failed(error),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_open_edge_launches_once_and_replacement_drops_the_old_answer() {
        let mut original = Flow::default();
        let request = original.update(true).unwrap();
        assert!(original.update(true).is_none());
        let mut replacement = Flow::default();
        let valid = replacement.update(true).unwrap();
        assert!(replacement.settle(request, Ok(None)).is_none());
        assert_eq!(
            replacement.settle(valid, Ok(Some("folder".into()))),
            Some(Outcome::Picked("folder".into()))
        );
        assert!(replacement.update(true).is_none());
        replacement.update(false);
        assert!(replacement.update(true).is_some());
    }
}
