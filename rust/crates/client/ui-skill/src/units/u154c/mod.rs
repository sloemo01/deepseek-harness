//! Native skill source, sent references and replay-stable tool rows.
pub mod catalog;
pub mod controller;
pub mod locales;
pub mod reference;
pub mod row;

pub const TOOL_SLOT: &str = "tool.call.toolview";
pub const TEXT_SLOT: &str = "conversation.user.text.node";
pub const KEY: &str = "skill";
pub const TEXT_PRIORITY: i32 = 100;
pub const INPUT_TRIGGER: char = '/';
pub const INPUT_ORDER: i32 = 2;

/// Adapters install each registration in the native plugin scope, returning its disposer.
pub trait SkillRegistry {
    fn dictionaries(&mut self) -> Box<dyn FnOnce()>;
    fn user_text(&mut self) -> Box<dyn FnOnce()>;
    fn tool_row(&mut self) -> Box<dyn FnOnce()>;
    fn sent_reference(&mut self, source: catalog::SkillSource) -> Box<dyn FnOnce()>;
    fn input_source(&mut self, source: catalog::SkillSource) -> Box<dyn FnOnce()>;
    /// Wire preset selection, plugin-manager changes and connection reset to the source.
    fn invalidation_events(&mut self, source: catalog::SkillSource) -> Box<dyn FnOnce()>;
}

/// Installation lifetime. Unmounting removes every contribution and cancels outstanding previews.
#[must_use]
pub struct Registration {
    source: catalog::SkillSource,
    disposers: Vec<Box<dyn FnOnce()>>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        while let Some(dispose) = self.disposers.pop() {
            dispose();
        }
        self.source.dispose();
    }
}

/// Install the native client plugin. The original host half does not register effects.
pub fn register(registry: &mut impl SkillRegistry, source: catalog::SkillSource) -> Registration {
    let disposers = vec![
        registry.dictionaries(),
        registry.user_text(),
        registry.tool_row(),
        registry.sent_reference(source.clone()),
        registry.invalidation_events(source.clone()),
        registry.input_source(source.clone()),
    ];
    Registration { source, disposers }
}
