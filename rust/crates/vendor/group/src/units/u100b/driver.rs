//! Activation backend seam for group entries.
//!
//! In the TypeScript source an `Entry` owns a cordis `Fiber`: it imports the
//! plugin module, patches its context onto the parent group's context, and
//! restarts the plugin when its config changes. That machinery belongs to the
//! loader runtime; `vendor/group` itself only ever drives it through
//! `entry.update(options, true, true)` (create-or-replace with a forced
//! restart) and `entry.fiber.dispose()`. This module defines that exact seam
//! plus a concrete driver that activates entries through `dsh_cordis`
//! runtimes.

use dsh_cordis::{Plugin, Runtime};
use dsh_prelude::{
    anyhow::{Result, bail},
    async_trait,
    serde_json::Value,
};
use std::sync::Arc;

use dsh_cordis::js_bridge::is_js_expr;

/// A running entry activation, analogous to the entry's cordis `Fiber`.
#[async_trait]
pub trait EntryFiber: Send + Sync {
    /// Stop the plugin and unwind its effects. Disposal is idempotent from
    /// the group's perspective: the fiber is dropped after this call.
    async fn dispose(self: Box<Self>);
}

/// Resolves and activates the plugin for one entry, mirroring the
/// create-or-replace restart lifecycle that `EntryGroup` applies to every
/// entry it creates or updates.
#[async_trait]
pub trait EntryDriver: Send + Sync {
    /// Import/resolve the plugin named by `options` and start it with the
    /// entry's config. Mirrors the fiber activation that
    /// `entry.update(options, true, true)` performs for a running or new
    /// entry: any previous fiber for the entry has already been disposed.
    async fn activate(&self, options: &Value) -> Result<Box<dyn EntryFiber>>;

    /// Effective disabled state of one entry's `disabled` option. A `!!js`
    /// expression node evaluates against the loader context in the source;
    /// drivers without an evaluator must reject rather than guess.
    fn resolve_disabled(&self, disabled: &Value) -> Result<bool>;
}

/// Boolean/null `disabled` resolution shared by drivers. `!!js` expression
/// nodes require a JavaScript evaluation scope and are rejected here.
pub fn resolve_static_disabled(disabled: &Value) -> Result<bool> {
    match disabled {
        Value::Null => Ok(false),
        Value::Bool(b) => Ok(*b),
        value if is_js_expr(value).is_some() => {
            bail!("disabled expression requires a JavaScript evaluation scope")
        }
        _ => bail!("disabled must be a boolean"),
    }
}

/// Resolves entry `name` specifiers to plugin instances.
///
/// This is the integration point with the loader's native/legacy plugin
/// resolution (`dsh-vendor-loader`'s registry in the migration tree).
pub trait PluginResolver: Send + Sync {
    fn resolve(&self, name: &str, options: &Value) -> Result<Arc<dyn Plugin>>;
}

struct RuntimeFiber {
    runtime: Option<Runtime>,
}

#[async_trait]
impl EntryFiber for RuntimeFiber {
    async fn dispose(mut self: Box<Self>) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown().await;
        }
    }
}

/// Concrete driver that mounts each entry's plugin in a dedicated
/// `dsh_cordis::Runtime`.
///
/// Integration note: the canonical Rust runtime mounts plugins through
/// `&mut Runtime` and unwinds activations in reverse order on shutdown, so a
/// group cannot yet mount entries into the shared runtime it was itself
/// mounted in with per-entry disposal granularity. Until that runtime hook
/// exists, each entry activation is isolated in its own runtime, which means
/// services do not propagate between sibling entries of a group the way they
/// do through the upstream context prototype chain. The group reconciliation
/// semantics themselves are independent of this limitation.
pub struct RuntimeDriver {
    resolver: Arc<dyn PluginResolver>,
    tree: Option<Arc<std::sync::Mutex<crate::units::u100b::group::TreeState>>>,
}

impl RuntimeDriver {
    pub fn new(resolver: Arc<dyn PluginResolver>) -> Self {
        Self {
            resolver,
            tree: None,
        }
    }

    /// Bind the driver to an entry tree. Entries marked `group: true` then
    /// activate as nested [`crate::units::u100b::Group`] plugins whose
    /// entries live in the same tree store, mirroring how upstream nested
    /// groups share their owning entry's tree.
    pub fn with_tree(
        mut self,
        tree: Arc<std::sync::Mutex<crate::units::u100b::group::TreeState>>,
    ) -> Self {
        self.tree = Some(tree);
        self
    }
}

#[async_trait]
impl EntryDriver for RuntimeDriver {
    async fn activate(&self, options: &Value) -> Result<Box<dyn EntryFiber>> {
        let name = options
            .get("name")
            .and_then(Value::as_str)
            .expect("validated entry name");
        let plugin: Arc<dyn Plugin> = if options.get("group") == Some(&Value::Bool(true))
            && let Some(tree) = &self.tree
        {
            // A nested group entry mounts the group plugin itself with the
            // entry list as its config; validation has already enforced the
            // array shape of `config` for group entries.
            let config = options
                .get("config")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let nested = RuntimeDriver {
                resolver: self.resolver.clone(),
                tree: self.tree.clone(),
            };
            Arc::new(crate::units::u100b::Group::new(
                config,
                tree.clone(),
                Arc::new(nested),
            ))
        } else {
            self.resolver.resolve(name, options)?
        };
        let mut runtime = Runtime::new();
        runtime.mount(plugin.as_ref()).await?;
        Ok(Box::new(RuntimeFiber {
            runtime: Some(runtime),
        }))
    }

    fn resolve_disabled(&self, disabled: &Value) -> Result<bool> {
        resolve_static_disabled(disabled)
    }
}
