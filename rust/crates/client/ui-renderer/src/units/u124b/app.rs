use std::any::Any;
use std::rc::Rc;

use super::registry::{RendererFailure, SlotRegistry};

/// Inputs available after the UI renderer's inject set activates.
#[derive(Clone)]
pub struct AssemblyDeps {
    /// Renderer-owned slot composition registry.
    pub slots: SlotRegistry,
}

/// Build the assembled application factory. The entire layout tree hangs from
/// the built-in `root` slot, the only ctx-level slot render in the application.
pub fn build_render_app(deps: AssemblyDeps) -> impl Fn() -> Result<Rc<dyn Any>, RendererFailure> {
    move || deps.slots.render_slot("root", Rc::new(()))
}
