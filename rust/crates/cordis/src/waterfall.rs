use crate::{BoxFuture, Context, ContextError};
use std::sync::{Arc, Mutex};

/// The one-shot continuation from `vendor/cordis/src/events.ts`. Dropping it
/// ends the dispatch without invoking later listeners or the fallback.
pub struct Next<'a, Output>(Box<dyn FnOnce() -> BoxFuture<'a, Output> + Send + 'a>);

impl<'a, Output> Next<'a, Output> {
    pub fn run(self) -> BoxFuture<'a, Output> {
        (self.0)()
    }
}

pub trait WaterfallListener<Input, Output>: Send + Sync {
    fn call<'a>(&'a self, input: &'a Input, next: Next<'a, Output>) -> BoxFuture<'a, Output>;
}

type Listener<Input, Output> = Arc<dyn WaterfallListener<Input, Output>>;
type Listeners<Input, Output> = Arc<Mutex<Vec<Listener<Input, Output>>>>;

/// An instance-owned typed event. Each dispatch takes a registration snapshot.
pub struct Waterfall<Input, Output> {
    listeners: Listeners<Input, Output>,
}

impl<Input: Sync + 'static, Output: 'static> Waterfall<Input, Output> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a listener as an effect on its owning plugin activation.
    pub fn on(
        &self,
        ctx: &Context,
        prepend: bool,
        listener: impl WaterfallListener<Input, Output> + 'static,
    ) -> Result<(), ContextError> {
        ctx.install(|effects| {
            let listener: Listener<_, _> = Arc::new(listener);
            let mut current = self.listeners.lock().expect("listeners poisoned");
            if prepend {
                current.insert(0, listener.clone());
            } else {
                current.push(listener.clone());
            }
            let listeners = self.listeners.clone();
            effects.push(move || async move {
                listeners
                    .lock()
                    .expect("listeners poisoned")
                    .retain(|entry| !Arc::ptr_eq(entry, &listener));
            });
            Ok(())
        })
    }

    pub async fn dispatch<'a>(
        &'a self,
        input: &'a Input,
        fallback: impl FnOnce() -> BoxFuture<'a, Output> + Send + 'a,
    ) -> Output {
        let listeners = self.listeners.lock().expect("listeners poisoned").clone();
        dispatch(
            &listeners,
            input,
            Next(Box::new(move || Box::pin(fallback()))),
        )
        .await
    }
}

impl<Input, Output> Default for Waterfall<Input, Output> {
    fn default() -> Self {
        Self {
            listeners: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

fn dispatch<'a, 'f, Input: Sync, Output: 'a>(
    listeners: &'a [Listener<Input, Output>],
    input: &'a Input,
    fallback: Next<'f, Output>,
) -> BoxFuture<'a, Output>
where
    'f: 'a,
{
    if let Some((outer, rest)) = listeners.split_first() {
        outer.call(
            input,
            Next(Box::new(move || dispatch(rest, input, fallback))),
        )
    } else {
        fallback.run()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Plugin, Runtime};
    use dsh_prelude::async_trait;

    struct Wrap;
    struct Veto;
    impl WaterfallListener<(), u32> for Wrap {
        fn call<'a>(&'a self, _: &'a (), next: Next<'a, u32>) -> BoxFuture<'a, u32> {
            Box::pin(async move { next.run().await + 1 })
        }
    }
    impl WaterfallListener<(), u32> for Veto {
        fn call<'a>(&'a self, _: &'a (), _: Next<'a, u32>) -> BoxFuture<'a, u32> {
            Box::pin(async { 41 })
        }
    }

    struct ListenersPlugin(Waterfall<(), u32>);
    #[async_trait]
    impl Plugin for ListenersPlugin {
        fn name(&self) -> &'static str {
            "listeners"
        }
        async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
            self.0.on(ctx, false, Veto)?;
            self.0.on(ctx, true, Wrap)?;
            Ok(())
        }
    }

    #[tokio::test]
    async fn prepend_wraps_and_veto_skips_fallback_until_plugin_is_removed() {
        let plugin = ListenersPlugin(Waterfall::new());
        let mut runtime = Runtime::new();
        runtime.mount(&plugin).await.unwrap();
        assert_eq!(
            plugin
                .0
                .dispatch(&(), || panic!("veto must skip fallback"))
                .await,
            42
        );
        runtime.shutdown().await;
        assert_eq!(plugin.0.dispatch(&(), || Box::pin(async { 7 })).await, 7);
    }
}
