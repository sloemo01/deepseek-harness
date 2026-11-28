//! Fixed-answer access stand-ins for client specifications.

use std::sync::Arc;

use dsh_cordis::Context;
use dsh_prelude::{anyhow, async_trait};

use super::core::{Listener, StaticObservable, Subscription};

/// Hook-shaped access props every slot component receives.
#[derive(Clone)]
pub struct AccessStandardProps {
    pub use_remote_access: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    pub use_access: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    pub use_session_access: Arc<dyn Fn(&str, &str) -> bool + Send + Sync>,
    pub use_workspace_access: Arc<dyn Fn(&str, &str) -> bool + Send + Sync>,
}

/// Access Hooks that allow every action on every resource.
pub fn allow_all_access() -> AccessStandardProps {
    AccessStandardProps {
        use_remote_access: Arc::new(|_| true),
        use_access: Arc::new(|_| true),
        use_session_access: Arc::new(|_, _| true),
        use_workspace_access: Arc::new(|_, _| true),
    }
}

fn fixed_observable(value: bool) -> StaticObservable<bool> {
    StaticObservable::new(value)
}

/// Effect installed for an allowed action. The callback is intentionally a
/// shared close-over-cleanup shape because access effects are idempotent in
/// the Rust plugin substrate.
pub type AccessEffect = Arc<dyn Fn() + Send + Sync + 'static>;

/// Callback creating one access effect.
pub type AccessEffectFactory = Arc<dyn Fn() -> AccessEffect + Send + Sync + 'static>;

/// A `remoteAccess` service whose answers never change.
pub struct StaticRemoteAccess {
    allows: Arc<dyn Fn(&str) -> bool + Send + Sync>,
}

impl StaticRemoteAccess {
    /// Construct and provide the service on `ctx`.
    pub fn install(
        ctx: &Context,
        allows: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Result<Arc<Self>, dsh_cordis::ContextError> {
        let service = Arc::new(Self::new(allows));
        ctx.provide_dynamic("remoteAccess", Arc::clone(&service))?;
        Ok(service)
    }

    pub fn new(allows: impl Fn(&str) -> bool + Send + Sync + 'static) -> Self {
        Self {
            allows: Arc::new(allows),
        }
    }

    /// Fixed answer for one resource/action pair. Kind and id are deliberately
    /// irrelevant because the double answers once per action on every resource.
    pub fn source(&self, _kind: &str, _id: &str, action: &str) -> StaticObservable<bool> {
        fixed_observable((self.allows)(action))
    }

    /// Subscribe convenience mirroring `HostObservable`; fixed observables
    /// never notify and their subscription is inert.
    pub fn subscribe_fixed(&self, _listener: Listener) -> Subscription {
        Subscription::new(|| {})
    }

    /// Install an allowed action's effects immediately. Refused actions return
    /// an inert disposer and never invoke the callback.
    pub fn when_access(
        &self,
        ctx: &Context,
        action: &str,
        callback: AccessEffectFactory,
    ) -> super::core::DisposeFn {
        if !(self.allows)(action) {
            return super::core::DisposeFn::noop();
        }
        let cleanup = callback();
        let cleanup_for_effect = Arc::clone(&cleanup);
        if ctx
            .effect(move || async move {
                cleanup_for_effect();
            })
            .is_err()
        {
            cleanup();
            return super::core::DisposeFn::noop();
        }
        super::core::DisposeFn::new(move || cleanup())
    }

    /// Resource-scoped form. Static answers ignore kind/id exactly as the oracle.
    pub fn when_resource_access(
        &self,
        ctx: &Context,
        _kind: &str,
        _id: &str,
        action: &str,
        callback: AccessEffectFactory,
    ) -> super::core::DisposeFn {
        self.when_access(ctx, action, callback)
    }
}

/// Concrete service wrapper through which a slot owner accepts the access
/// root contribution. Keeping this narrow seam here avoids reimplementing
/// slot machinery in the access double.
pub struct AccessRootContributionSink {
    pub provide_remote_access_hook:
        Arc<dyn Fn(Arc<dyn Fn(&str) -> StaticObservable<bool> + Send + Sync>) + Send + Sync>,
}

/// Plugin-shaped fixed access installer.
pub struct StaticAccessPlugin {
    pub name: &'static str,
    pub inject: Vec<&'static str>,
    allows: Arc<dyn Fn(&str) -> bool + Send + Sync>,
}

impl StaticAccessPlugin {
    pub fn allows(&self, action: &str) -> bool {
        (self.allows)(action)
    }

    /// Provide the service and, when the renderer sink is available, the
    /// matching global-resource keyed hook.
    pub fn apply(&self, ctx: &Context) -> Result<Arc<StaticRemoteAccess>, String> {
        let service = StaticRemoteAccess::install(ctx, {
            let allows = Arc::clone(&self.allows);
            move |action| allows(action)
        })
        .map_err(|error| error.to_string())?;
        if let Some(slots) = ctx.get_str::<AccessRootContributionSink>("slots") {
            let allows = Arc::clone(&self.allows);
            (slots.provide_remote_access_hook)(Arc::new(move |action| {
                fixed_observable(allows(action))
            }));
        }
        Ok(service)
    }
}

#[async_trait]
impl dsh_cordis::Plugin for StaticAccessPlugin {
    fn name(&self) -> &'static str {
        self.name
    }

    async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
        self.apply(ctx).map_err(anyhow::Error::msg)?;
        Ok(())
    }
}

/// Plugin standing in for the remote-access client row with fixed answers.
pub fn static_access_plugin(
    allows: impl Fn(&str) -> bool + Send + Sync + 'static,
) -> StaticAccessPlugin {
    StaticAccessPlugin {
        name: "client-test-runtime:static-access",
        inject: vec!["slots"],
        allows: Arc::new(allows),
    }
}

/// [`static_access_plugin`] allowing every action on every resource.
pub fn allow_all_access_plugin() -> StaticAccessPlugin {
    static_access_plugin(|_| true)
}
