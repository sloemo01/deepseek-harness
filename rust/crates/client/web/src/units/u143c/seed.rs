//! Native representation of the shell's static module seed protocol.
//!
//! The browser package seeds JavaScript identities such as React into a frozen
//! module table. The native product must not carry those JavaScript runtimes, so
//! this module preserves the registration, validation, ordering, and deferred-
//! metadata behavior while requiring the native integration to supply the concrete
//! module exports for the same platform specifiers.

use std::any::Any;
use std::sync::Arc;

use super::platform::PLATFORM_MODULES;

/// Type-erased exports of one statically seeded native module.
pub type StaticModuleExports = Arc<dyn Any + Send + Sync>;

/// Dependency resolution face supplied while a module factory materializes exports.
pub struct ClientBundleRequire<'a> {
    require: &'a dyn Fn(&str) -> Option<StaticModuleExports>,
    asset: &'a dyn Fn(&str) -> String,
}

impl<'a> ClientBundleRequire<'a> {
    pub fn new(
        require: &'a dyn Fn(&str) -> Option<StaticModuleExports>,
        asset: &'a dyn Fn(&str) -> String,
    ) -> Self {
        Self { require, asset }
    }

    /// Resolve a previously arrived shared module synchronously.
    pub fn require(&self, specifier: &str) -> Option<StaticModuleExports> {
        (self.require)(specifier)
    }

    /// Resolve a package asset reference through the startup carrier.
    pub fn asset(&self, reference: &str) -> String {
        (self.asset)(reference)
    }
}

/// One stylesheet's metadata and deferred text producer.
pub struct ClientModuleStylesheetDescriptor {
    pub text: Arc<dyn Fn(&ClientBundleRequire<'_>) -> String + Send + Sync>,
}

/// Metadata of one module artifact, with independently evaluated stylesheet text.
#[derive(Clone, Default)]
pub struct ClientModuleMeta {
    pub stylesheets: Vec<(String, Arc<ClientModuleStylesheetDescriptor>)>,
}

/// Produce resource metadata without evaluating stylesheet text.
pub type ClientModuleMetaFactory = Arc<dyn Fn() -> ClientModuleMeta + Send + Sync>;

/// Materialize native module exports without producing stylesheet resources.
pub type ClientModuleFactory =
    Arc<dyn for<'a> Fn(&ClientBundleRequire<'a>) -> StaticModuleExports + Send + Sync>;

/// One executable client entry or package-local chunk with optional deferred metadata.
#[derive(Clone)]
pub struct DshClientModuleManifest {
    pub id: String,
    pub chunk: Option<String>,
    pub factory: ClientModuleFactory,
    pub meta: Option<ClientModuleMetaFactory>,
}

impl DshClientModuleManifest {
    pub fn new(id: impl Into<String>, factory: ClientModuleFactory) -> Self {
        Self {
            id: id.into(),
            chunk: None,
            factory,
            meta: None,
        }
    }
}

/// Create a platform-module manifest whose factory returns the same native exports.
///
/// This is the exact native analogue of the source `platform(id, exports)` helper.
pub fn platform<T>(id: impl Into<String>, exports: T) -> DshClientModuleManifest
where
    T: Clone + Send + Sync + 'static,
{
    DshClientModuleManifest::new(
        id,
        Arc::new(move |_| Arc::new(exports.clone()) as StaticModuleExports),
    )
}

/// Static-shape facts extracted from a compiled artifact namespace.
///
/// TypeScript validates these dynamically with `Reflect.get`; native artifacts are
/// type-safe after construction, so integration validates this shape at the wire or
/// artifact boundary before constructing [`DshClientModuleManifest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompiledModuleShape {
    pub export_present: bool,
    pub id_matches: bool,
    pub factory_is_function: bool,
    pub meta: CompiledMetaShape,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompiledMetaShape {
    Absent,
    Function,
    Invalid,
}

/// Error produced when a library was not built with the static-linked manifest export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticLinkedError(pub String);

impl std::fmt::Display for StaticLinkedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StaticLinkedError {}

fn static_linked_error(id: &str) -> StaticLinkedError {
    StaticLinkedError(format!(
        "web boot: {id} must be built with staticLinked before shell assembly"
    ))
}

/// Validate the manifest shape a `staticLinked` library exports beside its exports.
pub fn validate_compiled_module(
    id: &str,
    shape: CompiledModuleShape,
) -> Result<(), StaticLinkedError> {
    if !shape.export_present
        || !shape.id_matches
        || !shape.factory_is_function
        || shape.meta == CompiledMetaShape::Invalid
    {
        return Err(static_linked_error(id));
    }
    Ok(())
}

/// Validate and order the initial module registrations in the shell seed table.
///
/// The source object literal fixes both membership and order. Native integrations
/// construct manifests for their own module implementations, then pass them here so
/// missing, duplicate, extra, or reordered platform identities fail before shell assembly.
pub fn verify_static_module_table(
    manifests: Vec<DshClientModuleManifest>,
) -> Result<Vec<DshClientModuleManifest>, StaticLinkedError> {
    if manifests.len() != PLATFORM_MODULES.len() {
        return Err(static_linked_error("static module table"));
    }
    for (manifest, expected) in manifests.iter().zip(PLATFORM_MODULES) {
        if manifest.id != expected {
            return Err(static_linked_error(expected));
        }
    }
    Ok(manifests)
}

/// Platform specifiers in exact seed-table order. JavaScript and metadata factories
/// are intentionally supplied by the native integration rather than evaluated here.
pub fn static_module_order() -> &'static [&'static str] {
    &PLATFORM_MODULES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_factories_return_the_same_exports_through_the_require_face() {
        let manifest = platform("react", "native-renderer".to_owned());
        let require = |_: &str| None;
        let asset = |reference: &str| reference.to_owned();
        let require = ClientBundleRequire::new(&require, &asset);
        let exports = (manifest.factory)(&require);
        assert_eq!(exports.downcast_ref::<String>().unwrap(), "native-renderer");
        assert_eq!(require.asset("plugins/x/a.svg"), "plugins/x/a.svg");
    }

    #[test]
    fn compiled_shape_validation_uses_the_exact_static_linked_error() {
        let valid = CompiledModuleShape {
            export_present: true,
            id_matches: true,
            factory_is_function: true,
            meta: CompiledMetaShape::Absent,
        };
        assert_eq!(validate_compiled_module("x", valid), Ok(()));
        for shape in [
            CompiledModuleShape {
                export_present: false,
                ..valid
            },
            CompiledModuleShape {
                id_matches: false,
                ..valid
            },
            CompiledModuleShape {
                factory_is_function: false,
                ..valid
            },
            CompiledModuleShape {
                meta: CompiledMetaShape::Invalid,
                ..valid
            },
        ] {
            assert_eq!(
                validate_compiled_module("x", shape),
                Err(StaticLinkedError(
                    "web boot: x must be built with staticLinked before shell assembly".into()
                ))
            );
        }
        assert_eq!(
            validate_compiled_module(
                "x",
                CompiledModuleShape {
                    meta: CompiledMetaShape::Function,
                    ..valid
                }
            ),
            Ok(())
        );
    }

    #[test]
    fn static_module_table_must_match_platform_order_exactly() {
        let manifests: Vec<_> = PLATFORM_MODULES
            .iter()
            .map(|id| platform(*id, id.to_owned()))
            .collect();
        assert_eq!(verify_static_module_table(manifests).unwrap().len(), 11);
        let missing: Vec<_> = PLATFORM_MODULES[..10]
            .iter()
            .map(|id| platform(*id, id.to_owned()))
            .collect();
        assert!(verify_static_module_table(missing).is_err());
        assert_eq!(static_module_order()[3], "react-dom/client");
    }
}
