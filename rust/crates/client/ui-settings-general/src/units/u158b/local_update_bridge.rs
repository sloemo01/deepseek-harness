//! Native shell carrier bridge for update status observations.
//!
//! The updater coordinator owns semantic state; this small bridge owns only the
//! preload-shaped fanout used by Settings. Subscriptions are window-owned and
//! removed by their returned disposer, so retained listener memory is bounded by
//! live Desktop windows rather than update history.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::units::u158a::types::{
    BridgeReply, DesktopBridgeFailure, DesktopChannelBridge, DesktopChannelState,
    DesktopUpdateBridge, DesktopUpdatePresentation, Unsubscribe,
};

type UpdateListener = Box<dyn Fn(DesktopUpdatePresentation) + 'static>;
type OpenAction = Rc<dyn Fn() -> BridgeReply<Result<(), DesktopBridgeFailure>> + 'static>;

/// Overlay channel configuration suspension onto the current semantic updater state.
/// This is the same projection the Electron main process applies before sending
/// `updatesPresentation` to product windows.
pub fn present_with_channel_configuration(
    presentation: &DesktopUpdatePresentation,
    channel: &DesktopChannelState,
) -> DesktopUpdatePresentation {
    DesktopUpdatePresentation {
        configuration_error: channel.error,
        ..presentation.clone()
    }
}

/// Local carrier implementation. It never chooses artifacts or authorizes
/// installation; the shell supplies the single privileged open action.
pub struct LocalDesktopUpdateBridge {
    channels: Option<Rc<dyn DesktopChannelBridge>>,
    presentation: Rc<RefCell<DesktopUpdatePresentation>>,
    listeners: Rc<RefCell<Vec<(u64, UpdateListener)>>>,
    next_listener: Cell<u64>,
    open_action: OpenAction,
}

impl LocalDesktopUpdateBridge {
    pub fn new(
        channels: Option<Rc<dyn DesktopChannelBridge>>,
        initial: DesktopUpdatePresentation,
        open_action: OpenAction,
    ) -> Self {
        Self {
            channels,
            presentation: Rc::new(RefCell::new(initial)),
            listeners: Rc::new(RefCell::new(Vec::new())),
            next_listener: Cell::new(0),
            open_action,
        }
    }

    /// Publish one authoritative updater presentation. The presentation is a
    /// fixed-size semantic value; no history is retained by this carrier.
    pub fn publish(&self, presentation: DesktopUpdatePresentation) {
        *self.presentation.borrow_mut() = presentation.clone();
        for (_, listener) in self.listeners.borrow().iter() {
            listener(presentation.clone());
        }
    }

    pub fn presentation(&self) -> DesktopUpdatePresentation {
        self.presentation.borrow().clone()
    }

    /// Republish the current updater presentation with one channel configuration overlay.
    pub fn publish_channel_configuration(
        &self,
        channel: &DesktopChannelState,
    ) -> DesktopUpdatePresentation {
        let presentation = present_with_channel_configuration(&self.presentation(), channel);
        self.publish(presentation.clone());
        presentation
    }

    /// Construct the shell-open action used when no separate updater prompt is
    /// packaged yet. It is an explicit typed failure rather than a silent no-op.
    pub fn unavailable_open() -> OpenAction {
        Rc::new(|| Box::pin(async { Err(DesktopBridgeFailure::Unavailable) }))
    }
}

impl DesktopUpdateBridge for LocalDesktopUpdateBridge {
    fn channels(&self) -> Option<Rc<dyn DesktopChannelBridge>> {
        self.channels.clone()
    }

    fn status(&self) -> BridgeReply<Result<DesktopUpdatePresentation, DesktopBridgeFailure>> {
        let presentation = self.presentation();
        Box::pin(async move { Ok(presentation) })
    }

    fn open(&self) -> BridgeReply<Result<(), DesktopBridgeFailure>> {
        (self.open_action)()
    }

    fn subscribe(&self, listener: UpdateListener) -> Unsubscribe {
        let id = self.next_listener.get().saturating_add(1);
        self.next_listener.set(id);
        self.listeners.borrow_mut().push((id, listener));
        let listeners = self.listeners.clone();
        Box::new(move || {
            listeners
                .borrow_mut()
                .retain(|(candidate, _)| *candidate != id);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u158a::types::{
        DesktopChannelError, DesktopUpdateChannel, DesktopUpdatePhase,
    };

    #[test]
    fn configuration_overlays_without_replacing_update_progress() {
        let mut presentation = DesktopUpdatePresentation::idle();
        presentation.phase = DesktopUpdatePhase::Downloading;
        presentation.percent = Some(42.0);
        let channel = DesktopChannelState {
            channel: Some(DesktopUpdateChannel::Stable),
            packaged_channel: DesktopUpdateChannel::Stable,
            changing: false,
            error: Some(DesktopChannelError::Format),
        };
        let projected = present_with_channel_configuration(&presentation, &channel);
        assert_eq!(projected.phase, DesktopUpdatePhase::Downloading);
        assert_eq!(projected.percent, Some(42.0));
        assert_eq!(
            projected.configuration_error,
            Some(DesktopChannelError::Format)
        );
    }
}
