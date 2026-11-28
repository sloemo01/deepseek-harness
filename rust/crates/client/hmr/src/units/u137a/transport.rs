use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    pin::Pin,
    rc::{Rc, Weak},
    task::{Context, Poll},
};

use dsh_prelude::futures::{Stream, channel::mpsc};

use super::{Delivery, Entries, Error, Follower, Frame, retry_after_failure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Generation(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FollowEnd {
    Ignored,
    Retry(Generation),
    Stopped,
}

#[derive(Default)]
pub struct ClientFollow {
    granted: bool,
    current: Option<Generation>,
    serial: u64,
    follower: Follower,
}

impl ClientFollow {
    fn next(&mut self) -> Generation {
        self.serial += 1;
        let next = Generation(self.serial);
        self.current = Some(next);
        next
    }

    /// Turn permission changes into a new physical follow or cancellation of the old one.
    pub fn access(&mut self, granted: bool) -> Option<Generation> {
        if self.granted == granted {
            return None;
        }
        self.granted = granted;
        self.current = None;
        granted.then(|| self.next())
    }

    pub fn receive<G, S: Entries<G>>(
        &mut self,
        generation: Generation,
        frame: Frame<G>,
        entries: &mut S,
    ) -> Result<Delivery, Error<S::Error>> {
        if self.current != Some(generation) {
            return Ok(Delivery::Ignored);
        }
        let result = self.follower.receive(generation.0, frame, entries);
        if matches!(
            result,
            Err(Error::MissingBaseline | Error::DuplicateBaseline)
        ) {
            self.current = None;
        }
        result
    }

    /// An orderly end means the Host service has been withdrawn and may be mounted again.
    pub fn ended(&mut self, generation: Generation, failure_code: Option<&str>) -> FollowEnd {
        if self.current != Some(generation) {
            return FollowEnd::Ignored;
        }
        if failure_code.is_none_or(retry_after_failure) {
            FollowEnd::Retry(self.next())
        } else {
            self.current = None;
            FollowEnd::Stopped
        }
    }
}

struct Subscriber<P, G> {
    principal: Rc<P>,
    tx: mpsc::UnboundedSender<Frame<G>>,
}

type Subscribers<P, G> = RefCell<BTreeMap<u64, Subscriber<P, G>>>;

pub struct HostEvents<P, G> {
    graph_for: Box<dyn Fn(&P) -> G>,
    subscribers: Rc<Subscribers<P, G>>,
    closed: Rc<Cell<bool>>,
    next: Cell<u64>,
}

impl<P, G> HostEvents<P, G> {
    pub fn new(graph_for: impl Fn(&P) -> G + 'static) -> Self {
        Self {
            graph_for: Box::new(graph_for),
            subscribers: Rc::default(),
            closed: Rc::default(),
            next: Cell::new(0),
        }
    }

    /// Called only after the RPC owner has authorized the invocation.
    pub fn follow(&self, principal: P) -> Option<HostFollow<P, G>> {
        if self.closed.get() {
            return None;
        }
        let id = self.next.get();
        self.next.set(id + 1);
        let principal = Rc::new(principal);
        let (tx, rx) = mpsc::unbounded();
        self.subscribers.borrow_mut().insert(
            id,
            Subscriber {
                principal: principal.clone(),
                tx,
            },
        );
        let mut stream = HostFollow {
            id,
            subscribers: Rc::downgrade(&self.subscribers),
            closed: self.closed.clone(),
            baseline: None,
            rx,
        };
        stream.baseline = Some(Box::new(Frame::Baseline {
            graph: (self.graph_for)(&principal),
        }));
        Some(stream)
    }

    pub fn graph_changed(&self) {
        let followers: Vec<_> = self
            .subscribers
            .borrow()
            .values()
            .map(|follower| (follower.principal.clone(), follower.tx.clone()))
            .collect();
        for (principal, tx) in followers {
            let _ = tx.unbounded_send(Frame::Graph {
                graph: (self.graph_for)(&principal),
            });
        }
    }

    pub fn rebuilt(&self, id: &str, rev: &str) {
        for follower in self.subscribers.borrow().values() {
            let _ = follower.tx.unbounded_send(Frame::Rebuilt {
                id: id.to_owned(),
                rev: rev.to_owned(),
            });
        }
    }
}

impl<P, G> Drop for HostEvents<P, G> {
    fn drop(&mut self) {
        self.closed.set(true);
        for subscriber in self.subscribers.borrow().values() {
            subscriber.tx.close_channel();
        }
    }
}

pub struct HostFollow<P, G> {
    id: u64,
    subscribers: Weak<Subscribers<P, G>>,
    closed: Rc<Cell<bool>>,
    baseline: Option<Box<Frame<G>>>,
    rx: mpsc::UnboundedReceiver<Frame<G>>,
}

impl<P, G> Stream for HostFollow<P, G> {
    type Item = Frame<G>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.closed.get() {
            return Poll::Ready(None);
        }
        if let Some(baseline) = self.baseline.take() {
            return Poll::Ready(Some(*baseline));
        }
        Pin::new(&mut self.rx).poll_next(cx)
    }
}

impl<P, G> Drop for HostFollow<P, G> {
    fn drop(&mut self) {
        if let Some(subscribers) = self.subscribers.upgrade() {
            subscribers.borrow_mut().remove(&self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use dsh_prelude::futures::{StreamExt, executor::block_on};

    use super::*;

    #[test]
    fn each_principal_gets_own_baseline_then_ordered_updates_until_unload() {
        let revision = Rc::new(Cell::new(1));
        let host = HostEvents::new({
            let revision = revision.clone();
            move |owner: &bool| (*owner, revision.get())
        });
        let mut owner = host.follow(true).unwrap();
        let mut peer = host.follow(false).unwrap();
        host.rebuilt("plugin", "2");
        revision.set(2);
        host.graph_changed();
        assert_eq!(
            block_on(owner.next()),
            Some(Frame::Baseline { graph: (true, 1) })
        );
        assert_eq!(
            block_on(peer.next()),
            Some(Frame::Baseline { graph: (false, 1) })
        );
        let rebuilt = Some(Frame::Rebuilt {
            id: "plugin".into(),
            rev: "2".into(),
        });
        assert_eq!(block_on(owner.next()), rebuilt);
        assert_eq!(block_on(peer.next()), rebuilt);
        assert_eq!(
            block_on(owner.next()),
            Some(Frame::Graph { graph: (true, 2) })
        );
        assert_eq!(
            block_on(peer.next()),
            Some(Frame::Graph { graph: (false, 2) })
        );
        drop(peer);
        assert_eq!(host.subscribers.borrow().len(), 1);
        host.rebuilt("plugin", "3");
        drop(host);
        assert_eq!(block_on(owner.next()), None);
    }

    #[test]
    fn only_current_access_can_retry_and_non_transient_errors_stop_the_stream() {
        let mut client = ClientFollow::default();
        let first = client.access(true).unwrap();
        let FollowEnd::Retry(second) = client.ended(first, Some("gateway/service-unavailable"))
        else {
            panic!()
        };
        assert_ne!(first, second);
        assert_eq!(client.ended(first, None), FollowEnd::Ignored);
        assert_eq!(
            client.ended(second, Some("gateway/access-denied")),
            FollowEnd::Stopped
        );
        assert_eq!(client.access(true), None);
        client.access(false);
        let next = client.access(true).unwrap();
        assert_ne!(next, second);
        client.access(false);
        assert_eq!(client.ended(next, None), FollowEnd::Ignored);
    }
}
