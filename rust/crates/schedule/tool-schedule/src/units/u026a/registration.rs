//! Scoped registration orchestration behind narrow registry facades.
//!
//! The native scoped tool registry and system-prompt service are separate
//! migration units. These traits expose exactly the operations this plugin
//! needs, while [`register_schedule_tools`] owns the ordering, rollback,
//! dynamic guidance visibility, and reverse-order teardown behavior that the
//! TypeScript Cordis effects provide.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use crate::units::u026a::copy::{
    MANAGEMENT_AUTHORIZATION, SYSTEM_PROMPT_ORDER_KEY, SYSTEM_PROMPT_SECTION_NAME,
};
use crate::units::u026a::toolset::{ScheduleToolDefinition, ScheduleToolset};

/// Opaque scope identity chosen by the host scoped-registry adapter.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScheduleScopeKey(pub String);

impl ScheduleScopeKey {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
}

/// One registration owned by the mounting scope. Invoking it removes the contribution.
pub type RegistrationDisposer = Box<dyn FnOnce() + Send>;

/// Failure of a registry facade while mounting the plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleRegistrationError {
    pub operation: &'static str,
    pub message: String,
}

impl ScheduleRegistrationError {
    pub fn new(operation: &'static str, message: impl Into<String>) -> Self {
        Self {
            operation,
            message: message.into(),
        }
    }
}

impl fmt::Display for ScheduleRegistrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed: {}", self.operation, self.message)
    }
}

impl Error for ScheduleRegistrationError {}

/// Registry-ready Schedule tool plus the executor that owns its behavior.
#[derive(Clone)]
pub struct ScheduleToolRegistration {
    pub definition: ScheduleToolDefinition,
    pub executor: Arc<ScheduleToolset>,
}

/// Narrow facade of the scoped `ctx.tools` registry.
pub trait ScopedToolRegistryFacade: Send + Sync {
    /// Insert one visible definition in `scope` and return its exact removal effect.
    fn register_tool(
        &self,
        scope: &ScheduleScopeKey,
        registration: ScheduleToolRegistration,
    ) -> Result<RegistrationDisposer, ScheduleRegistrationError>;

    /// Whether `name` resolves for a requesting scope after scoped shadowing
    /// and every inherited restriction. This is the same live view the
    /// TypeScript guidance reads through `ctx.tools.get(name, scope)`.
    fn tool_visible(&self, name: &str, requesting_scope: &ScheduleScopeKey) -> bool;
}

/// Dynamic text of the shared guidance, evaluated for each prompt assembly scope.
pub type SchedulePromptText = Arc<dyn Fn(&ScheduleScopeKey) -> String + Send + Sync>;

/// System-prompt contribution registered by this plugin.
#[derive(Clone)]
pub struct ScheduleSystemPromptSection {
    pub name: &'static str,
    pub order_key: &'static str,
    pub text: SchedulePromptText,
}

/// Narrow facade of the scoped `ctx.systemPrompt` registry.
pub trait SystemPromptRegistryFacade: Send + Sync {
    fn register_section(
        &self,
        scope: &ScheduleScopeKey,
        section: ScheduleSystemPromptSection,
    ) -> Result<RegistrationDisposer, ScheduleRegistrationError>;
}

/// Effects owned by one successful mount. Dropping the mount without calling
/// [`ScheduleToolsMount::dispose`] still runs the same reverse-order teardown.
pub struct ScheduleToolsMount {
    disposers: Vec<RegistrationDisposer>,
}

impl fmt::Debug for ScheduleToolsMount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScheduleToolsMount")
            .field("pending", &self.disposers.len())
            .finish()
    }
}

impl ScheduleToolsMount {
    /// Remove contributions newest-first, matching Cordis effect unwinding.
    /// A second call is a no-op because disposal has already transferred ownership.
    pub fn dispose(&mut self) {
        while let Some(dispose) = self.disposers.pop() {
            dispose();
        }
    }
}

impl Drop for ScheduleToolsMount {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn rollback(disposers: &mut Vec<RegistrationDisposer>) {
    while let Some(dispose) = disposers.pop() {
        dispose();
    }
}

/// Register the four Schedule tools and shared guidance in the scope whose
/// Schedule service `tools` executor consumes.
///
/// Registration order is the TypeScript order: guidance first, then create,
/// list, view, and edit. A failure rolls back every earlier contribution
/// newest-first, as a failed Cordis activation does. The guidance text is not
/// a fixed string: it asks the live scoped tool view for every prompt assembly
/// and appears exactly when a mutation tool remains visible.
pub fn register_schedule_tools(
    scope: &ScheduleScopeKey,
    executor: Arc<ScheduleToolset>,
    tools: Arc<dyn ScopedToolRegistryFacade>,
    system_prompt: Arc<dyn SystemPromptRegistryFacade>,
) -> Result<ScheduleToolsMount, ScheduleRegistrationError> {
    let mut disposers = Vec::new();
    let text_tools = tools.clone();
    let text: SchedulePromptText = Arc::new(move |requesting_scope| {
        if text_tools.tool_visible("schedule_create", requesting_scope)
            || text_tools.tool_visible("schedule_edit", requesting_scope)
        {
            MANAGEMENT_AUTHORIZATION.to_owned()
        } else {
            String::new()
        }
    });
    let section = ScheduleSystemPromptSection {
        name: SYSTEM_PROMPT_SECTION_NAME,
        order_key: SYSTEM_PROMPT_ORDER_KEY,
        text,
    };
    match system_prompt.register_section(scope, section) {
        Ok(dispose) => disposers.push(dispose),
        Err(error) => return Err(error),
    }

    for definition in executor.definitions() {
        match tools.register_tool(
            scope,
            ScheduleToolRegistration {
                definition,
                executor: executor.clone(),
            },
        ) {
            Ok(dispose) => disposers.push(dispose),
            Err(error) => {
                rollback(&mut disposers);
                return Err(error);
            }
        }
    }
    Ok(ScheduleToolsMount { disposers })
}
