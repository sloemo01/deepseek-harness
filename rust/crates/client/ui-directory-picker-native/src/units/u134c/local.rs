//! GPUI platform-chooser adapter.
//!
//! The Electron source exposes a narrow local bridge whose main-process side
//! deduplicates concurrent requests for the application window. GPUI is the
//! native application shell, so this adapter invokes its platform dialog
//! directly and preserves that one-dialog-per-picker behavior without a
//! browser, preload script, or IPC runtime.

use std::cell::RefCell;
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;

use dsh_prelude::futures::{FutureExt, channel::oneshot, future::Shared};
use dsh_ui_prelude::gpui::{App, AsyncApp, PathPromptOptions, SharedString};

use super::flow::{NativeFlowInjected, PickFuture, PickResult};

async fn read_paths(
    reply: oneshot::Receiver<dsh_prelude::anyhow::Result<Option<Vec<PathBuf>>>>,
) -> PickResult {
    match reply.await {
        Ok(Ok(paths)) => Ok(paths.and_then(|paths| {
            paths
                .into_iter()
                .next()
                .map(|path| path.to_string_lossy().into_owned())
        })),
        Ok(Err(error)) => Err(error.to_string()),
        Err(cancelled) => Err(cancelled.to_string()),
    }
}

fn foreground_primary_window(cx: &mut App) {
    if let Some(window) = cx.windows().first().copied() {
        let _ = window.update(cx, |_, window, _| window.activate_window());
    }
    cx.activate(true);
}

/// Open one GPUI platform chooser configured exactly as a single-directory
/// picker: no files, directories enabled, no multiple selection. `prompt` is
/// the platform dialog prompt when the platform honors one; the Electron local
/// bridge did not supply copy, so production composition uses `None`.
///
/// Cancellation and platform failure are returned as-is. This function never
/// retries through another picker backend.
pub fn pick_local(cx: &mut App, prompt: Option<SharedString>) -> impl Future<Output = PickResult> {
    // The Electron bridge restores/shows/focuses its owning window before the
    // modal. GPUI window activation performs the same platform operation,
    // including restoring a minimized Windows window.
    foreground_primary_window(cx);
    let reply = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt,
    });
    async move { read_paths(reply).await }
}

type SharedPick = Shared<PickFuture>;

#[derive(Default)]
struct PendingPicks {
    generation: u64,
    active: Option<(u64, SharedPick)>,
}

/// Window-equivalent local chooser bridge.
///
/// Clones share pending state. While one platform chooser is unanswered, every
/// additional `pick` awaits the same answer instead of opening a stacked
/// dialog, matching `installDesktopDirectoryPicker`'s per-window `WeakMap` in
/// the source Desktop shell. Settlement clears the bridge so the next request
/// can open normally.
#[derive(Clone, Default)]
pub struct LocalDirectoryPicker {
    prompt: Option<SharedString>,
    pending: Rc<RefCell<PendingPicks>>,
}

impl LocalDirectoryPicker {
    pub fn new(prompt: Option<SharedString>) -> Self {
        Self {
            prompt,
            pending: Rc::new(RefCell::new(PendingPicks::default())),
        }
    }

    /// Start or join the current local chooser. The `AsyncApp` is used only to
    /// enter the GPUI app when the shared upstream first launches; no App
    /// reference is held across the dialog lifetime.
    pub fn pick(&self, app: AsyncApp) -> PickFuture {
        if let Some((_, shared)) = self.pending.borrow().active.as_ref() {
            let shared = shared.clone();
            return async move { shared.await }.boxed_local();
        }

        let generation = {
            let mut pending = self.pending.borrow_mut();
            pending.generation += 1;
            pending.generation
        };
        let prompt = self.prompt.clone();
        // Starting the chooser is eager, as it is for the Electron IPC promise:
        // dropping or never polling the returned future must not retract or
        // prevent the native dialog. Only settlement is asynchronous.
        let reply = match app.update(|cx| {
            foreground_primary_window(cx);
            cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt,
            })
        }) {
            Ok(reply) => Ok(reply),
            Err(error) => Err(error.to_string()),
        };
        let pending_weak = Rc::downgrade(&self.pending);
        let upstream = async move {
            let result = match reply {
                Ok(reply) => read_paths(reply).await,
                Err(error) => Err(error),
            };
            if let Some(pending) = pending_weak.upgrade() {
                let mut pending = pending.borrow_mut();
                if pending
                    .active
                    .as_ref()
                    .is_some_and(|(active, _)| *active == generation)
                {
                    pending.active = None;
                }
            }
            result
        };
        let shared = upstream.boxed_local().shared();
        self.pending.borrow_mut().active = Some((generation, shared.clone()));
        shared.boxed_local()
    }

    /// Bind this local bridge into the exact no-argument picker face consumed
    /// by the renderless flow.
    pub fn injected(&self, cx: &App) -> NativeFlowInjected {
        let app = cx.to_async();
        let picker = self.clone();
        NativeFlowInjected::from_boxed(Rc::new(move || picker.pick(app.clone())))
    }
}

/// Construct the injected face for production GPUI-local composition.
pub fn local_injected(cx: &App, prompt: Option<SharedString>) -> NativeFlowInjected {
    LocalDirectoryPicker::new(prompt).injected(cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_reply_conversion_preserves_selection_cancellation_and_failure() {
        let (selected_tx, selected_rx) = oneshot::channel();
        selected_tx
            .send(Ok(Some(vec![PathBuf::from("/picked")])))
            .unwrap();
        assert_eq!(
            dsh_prelude::futures::executor::block_on(read_paths(selected_rx)),
            Ok(Some("/picked".into()))
        );

        let (cancelled_tx, cancelled_rx) = oneshot::channel();
        cancelled_tx.send(Ok(None)).unwrap();
        assert_eq!(
            dsh_prelude::futures::executor::block_on(read_paths(cancelled_rx)),
            Ok(None)
        );

        let (empty_tx, empty_rx) = oneshot::channel();
        empty_tx.send(Ok(Some(Vec::new()))).unwrap();
        assert_eq!(
            dsh_prelude::futures::executor::block_on(read_paths(empty_rx)),
            Ok(None)
        );

        let (failed_tx, failed_rx) = oneshot::channel();
        failed_tx
            .send(Err(dsh_prelude::anyhow::Error::msg("portal unavailable")))
            .unwrap();
        assert_eq!(
            dsh_prelude::futures::executor::block_on(read_paths(failed_rx)),
            Err("portal unavailable".into())
        );
    }
}
