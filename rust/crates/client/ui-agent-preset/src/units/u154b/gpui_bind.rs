//! GPUI binding for the snapshot stores: re-render a view whenever a store it
//! reads publishes (the native counterpart of the renderer's `useStore`).

use std::rc::Rc;

use dsh_ui_prelude::futures::StreamExt;
use dsh_ui_prelude::futures::channel::mpsc;
use dsh_ui_prelude::gpui::{Context, Task};

use super::store::{SnapshotStore, Subscription};

/// Keeps a store observation alive; dropping it stops notifications.
pub struct StoreObservation {
    stop: Option<Subscription>,
    _task: Task<()>,
}

impl Drop for StoreObservation {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop();
        }
    }
}

/// Call `cx.notify()` on the observing entity after each `store.set`;
/// coalesces bursts into one notification per executor turn.
pub fn observe_store<V: 'static, T: 'static>(
    store: &SnapshotStore<T>,
    cx: &mut Context<V>,
) -> StoreObservation {
    let (tx, mut rx) = mpsc::unbounded::<()>();
    let stop = store.subscribe(Rc::new(move || {
        let _ = tx.unbounded_send(());
    }));
    let task = cx.spawn(async move |this, cx| {
        while rx.next().await.is_some() {
            while rx.try_recv().is_ok() {}
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    });
    StoreObservation {
        stop: Some(stop),
        _task: task,
    }
}
