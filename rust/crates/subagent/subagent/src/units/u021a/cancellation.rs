//! Small AbortController/AbortSignal equivalent used at migration boundaries.

use dsh_prelude::tokio::sync::watch;

/// Read-only cancellation signal. The first abort wins, matching JavaScript's AbortSignal.
#[derive(Clone, Debug)]
pub struct AbortSignal {
    receiver: watch::Receiver<bool>,
}

impl AbortSignal {
    pub fn aborted(&self) -> bool {
        *self.receiver.borrow()
    }

    /// Wait until the signal aborts. If the controller is dropped unaborted,
    /// this future remains pending, matching an AbortSignal that never fires.
    pub async fn aborted_future(&self) {
        let mut receiver = self.receiver.clone();
        loop {
            if *receiver.borrow_and_update() {
                return;
            }
            if receiver.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }
}

/// Owner side of one cancellation signal.
#[derive(Debug, Clone)]
pub struct AbortController {
    sender: watch::Sender<bool>,
}

impl AbortController {
    pub fn new() -> (Self, AbortSignal) {
        let (sender, receiver) = watch::channel(false);
        (Self { sender }, AbortSignal { receiver })
    }

    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            receiver: self.sender.subscribe(),
        }
    }

    /// Returns true when this call performed the first abort.
    pub fn abort(&self) -> bool {
        self.sender.send_if_modified(|aborted| {
            if *aborted {
                false
            } else {
                *aborted = true;
                true
            }
        })
    }
}
