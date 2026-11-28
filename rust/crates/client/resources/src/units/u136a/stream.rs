use dsh_prelude::futures::{
    StreamExt,
    future::{AbortHandle, Abortable, LocalBoxFuture},
    stream::LocalBoxStream,
};

use super::{Lease, Provider, StreamSink};

pub struct LocalProvider<V, E, Open, Spawn> {
    open: Open,
    spawn: Spawn,
    types: std::marker::PhantomData<fn() -> (V, E)>,
}

impl<V, E, Open, Spawn> LocalProvider<V, E, Open, Spawn>
where
    Open: Fn(&str) -> LocalBoxStream<'static, Result<V, E>>,
    Spawn: Fn(LocalBoxFuture<'static, ()>),
{
    pub fn new(open: Open, spawn: Spawn) -> Self {
        Self {
            open,
            spawn,
            types: std::marker::PhantomData,
        }
    }
}

impl<V: 'static, E: 'static, Open, Spawn> Provider<V, E> for LocalProvider<V, E, Open, Spawn>
where
    Open: Fn(&str) -> LocalBoxStream<'static, Result<V, E>>,
    Spawn: Fn(LocalBoxFuture<'static, ()>),
{
    fn open(&self, address: &str, sink: StreamSink<V, E>) -> Lease {
        let mut stream = (self.open)(address);
        let (cancel, registration) = AbortHandle::new_pair();
        (self.spawn)(Box::pin(async move {
            let mut stream = Abortable::new(&mut stream, registration);
            while let Some(frame) = stream.next().await {
                sink.send(frame);
            }
            sink.finish();
        }));
        Lease::new(move || cancel.abort())
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use dsh_prelude::futures::{channel::mpsc, executor::LocalPool, task::LocalSpawnExt};

    use super::*;
    use crate::units::u136a::{Registry, Snapshot};

    #[test]
    fn async_provider_is_shared_cancels_on_final_release_and_reopens() {
        let mut pool = LocalPool::new();
        let spawner = pool.spawner();
        let streams = Rc::new(RefCell::new(Vec::new()));
        let registry = Registry::default();
        let registration = registry
            .register(
                "feed".into(),
                Rc::new(LocalProvider::new(
                    {
                        let streams = streams.clone();
                        move |_| {
                            let (tx, rx) = mpsc::unbounded();
                            streams.borrow_mut().push(tx);
                            rx.boxed_local()
                        }
                    },
                    move |task| spawner.spawn_local(task).unwrap(),
                )),
            )
            .unwrap();
        let address = "dsh-resource://feed/item";
        let source = registry.source(address);
        let pin = registry.pin(address);
        let observer = source.subscribe(|| {});
        assert_eq!(streams.borrow().len(), 1);
        streams.borrow()[0].unbounded_send(Ok(7)).unwrap();
        streams.borrow()[0].unbounded_send(Err("failed")).unwrap();
        pool.run_until_stalled();
        assert_eq!(
            *source.snapshot(),
            Snapshot::Failed {
                last: Some(Rc::new(7)),
                failure: "failed"
            }
        );
        drop(pin);
        assert!(!streams.borrow()[0].is_closed());
        drop(observer);
        pool.run_until_stalled();
        assert!(streams.borrow()[0].is_closed());
        assert_eq!(*source.snapshot(), Snapshot::Loading);
        let _pin = registry.pin(address);
        assert_eq!(streams.borrow().len(), 2);
        drop(registration);
        pool.run_until_stalled();
        assert!(streams.borrow()[1].is_closed());
        assert_eq!(*source.snapshot(), Snapshot::None);
    }
}
