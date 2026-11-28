//! Plugin-composition lifecycle for the workflow tool behind explicit
//! registry facades.

use std::sync::{Arc, Mutex};

use crate::units::u035c::contracts::{
    ContentBlock, WorkflowToolDefinition, WorkflowToolOutput, present_workflow_call,
    present_workflow_call_json, present_workflow_result, render_tool_output,
    render_tool_output_blocks, system_prompt_retirement, system_prompt_text,
    workflow_tool_definition,
};
use crate::units::u035c::contracts::{ToolCallView, ToolResultView};
use crate::units::u035c::record::{
    WorkflowEventBus, WorkflowLogger, WorkflowRecordMirror, WorkflowRecorder,
    create_workflow_record_mirror, create_workflow_recorder,
};
use crate::units::u035c::runtime::{
    WorkflowEngineFacade, WorkflowExecutionContext, WorkflowJobRegistry, execute_workflow_tool,
};
use crate::units::u035c::types::{Config, ResolvedConfig, WorkflowCallArgs, WorkflowToolError};
use dsh_prelude::serde_json::Value;

/// Canonical system-prompt order key value for `TOOL_WORKFLOW`.
pub const TOOL_WORKFLOW_SECTION_ORDER: f64 = 2600.0;

/// One registration removal owned by a registry facade.
pub type RegistrationDisposer = Box<dyn FnOnce() + Send>;

/// System-prompt section registration data.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemPromptSection {
    /// Stable section name.
    pub name: String,
    /// Ordering key.
    pub order: f64,
    /// Active guidance text.
    pub text: String,
    /// Text retained when the tool disappears.
    pub retirement: String,
}

/// System-prompt registry facade used by the plugin.
pub trait SystemPromptRegistry: Send + Sync {
    /// Resolve a canonical section-order key.
    fn section_order(&self, key: &str) -> f64;
    /// Register a section and return its removal effect.
    fn register_section(
        &self,
        section: SystemPromptSection,
    ) -> Result<RegistrationDisposer, WorkflowToolError>;
}

/// Tool registry facade used by the plugin.
pub trait WorkflowToolRegistry: Send + Sync {
    /// Register one tool and return its removal effect. A duplicate or otherwise
    /// rejected registration fails loudly.
    fn register_tool(
        &self,
        tool: Arc<RegisteredWorkflowTool>,
    ) -> Result<RegistrationDisposer, WorkflowToolError>;
}

/// Dynamic lookup of the optional jobs registry, mirroring `ctx.get('jobs')`
/// at each execution rather than capture at plugin load.
pub type WorkflowJobsLookup = Arc<dyn Fn() -> Option<Arc<dyn WorkflowJobRegistry>> + Send + Sync>;

/// Plugin-context facade supplying exactly the services `apply` injects or
/// optionally reads in the TypeScript composition.
pub trait WorkflowPluginContext: Send + Sync {
    /// Workflow event bus (`ctx.on`).
    fn workflow_events(&self) -> Arc<dyn WorkflowEventBus>;
    /// Injected workflow engine (`ctx.workflowEngine`).
    fn workflow_engine(&self) -> Arc<dyn WorkflowEngineFacade>;
    /// Optional job registry lookup (`ctx.get('jobs')`) evaluated per call.
    fn jobs_lookup(&self) -> WorkflowJobsLookup;
    /// Injected system-prompt registry.
    fn system_prompt(&self) -> Arc<dyn SystemPromptRegistry>;
    /// Injected tool registry.
    fn tools(&self) -> Arc<dyn WorkflowToolRegistry>;
    /// Plugin logger.
    fn logger(&self) -> Arc<dyn WorkflowLogger>;
}

/// A registered workflow tool: static model-facing definition plus the pure
/// presentation and execution behavior closed over its composition.
pub struct RegisteredWorkflowTool {
    definition: WorkflowToolDefinition,
    config: ResolvedConfig,
    engine: Arc<dyn WorkflowEngineFacade>,
    jobs_lookup: WorkflowJobsLookup,
    recorder: WorkflowRecorder,
    mirror: WorkflowRecordMirror,
    logger: Arc<dyn WorkflowLogger>,
}

impl RegisteredWorkflowTool {
    /// Create the registered tool object.
    pub fn new(
        definition: WorkflowToolDefinition,
        config: ResolvedConfig,
        engine: Arc<dyn WorkflowEngineFacade>,
        jobs_lookup: WorkflowJobsLookup,
        recorder: WorkflowRecorder,
        mirror: WorkflowRecordMirror,
        logger: Arc<dyn WorkflowLogger>,
    ) -> Self {
        Self {
            definition,
            config,
            engine,
            jobs_lookup,
            recorder,
            mirror,
            logger,
        }
    }

    /// Static registration data.
    pub fn definition(&self) -> &WorkflowToolDefinition {
        &self.definition
    }

    /// Execute one validated call.
    pub async fn execute(
        &self,
        args: &WorkflowCallArgs,
        exec: &WorkflowExecutionContext,
    ) -> Result<WorkflowToolOutput, WorkflowToolError> {
        let jobs = (self.jobs_lookup)();
        execute_workflow_tool(
            self.engine.as_ref(),
            jobs.as_ref().map(|jobs| jobs.as_ref()),
            &self.recorder,
            &self.mirror,
            Arc::clone(&self.logger),
            &self.config,
            args,
            exec,
        )
        .await
    }

    /// Render a successful output value as the tool's model-visible content.
    pub fn render_output(&self, args: &WorkflowCallArgs, value: &WorkflowToolOutput) -> String {
        render_tool_output(args, value, self.config.max_result_chars)
    }

    /// Render a successful output value in the exact content-block envelope.
    pub fn render_output_blocks(
        &self,
        args: &WorkflowCallArgs,
        value: &WorkflowToolOutput,
    ) -> Vec<ContentBlock> {
        render_tool_output_blocks(args, value, self.config.max_result_chars)
    }

    /// Present the pending generic card.
    pub fn present_call(&self, args: &WorkflowCallArgs) -> ToolCallView {
        present_workflow_call(args)
    }

    /// Replay-safe JSON presentation adapter used when logged args may be malformed.
    pub fn present_call_json(&self, args: &Value) -> Option<ToolCallView> {
        present_workflow_call_json(args)
    }

    /// Present the completed generic card.
    pub fn present_result<R>(&self, args: &WorkflowCallArgs, result: &R) -> ToolResultView {
        present_workflow_result(args, result)
    }
}

/// Ownership handle of one applied plugin. Disposing removes the tool and its
/// prompt section in reverse registration order; workflow-event listener
/// lifetime remains owned by the scoped context facade, as Cordis fiber
/// effects are in the TypeScript runtime.
pub struct WorkflowPluginHandle {
    tool: Arc<RegisteredWorkflowTool>,
    disposers: Mutex<Vec<RegistrationDisposer>>,
}

impl WorkflowPluginHandle {
    /// The registered tool.
    pub fn tool(&self) -> Arc<RegisteredWorkflowTool> {
        Arc::clone(&self.tool)
    }

    /// Dispose this plugin registration. Idempotent.
    pub fn dispose(&self) {
        let mut disposers = self
            .disposers
            .lock()
            .expect("workflow plugin disposers poisoned");
        while let Some(disposer) = disposers.pop() {
            disposer();
        }
    }
}

/// Apply the plugin: resolve config defaults, create the recorder/mirror and
/// subscribe workflow events, register the tool-owned prompt section, then
/// register the configured tool. The registration effects are explicit in
/// this facade and represent what Cordis ties to the plugin fiber in the
/// TypeScript runtime.
pub fn apply(
    ctx: &dyn WorkflowPluginContext,
    config: &Config,
) -> Result<WorkflowPluginHandle, WorkflowToolError> {
    let resolved = ResolvedConfig::resolve(config)
        .map_err(|message| WorkflowToolError::External { message })?;
    let events = ctx.workflow_events();
    let logger = ctx.logger();
    let recorder = create_workflow_recorder(events.as_ref(), Arc::clone(&logger));
    let mirror = create_workflow_record_mirror(events.as_ref());

    let prompt = SystemPromptSection {
        name: format!("tool:{}", resolved.tool_name),
        order: ctx.system_prompt().section_order("TOOL_WORKFLOW"),
        text: system_prompt_text(&resolved.tool_name),
        retirement: system_prompt_retirement(&resolved.tool_name),
    };
    let prompt_disposer = ctx.system_prompt().register_section(prompt)?;

    let definition = workflow_tool_definition(&resolved);
    let tool = Arc::new(RegisteredWorkflowTool::new(
        definition,
        resolved,
        ctx.workflow_engine(),
        ctx.jobs_lookup(),
        recorder,
        mirror,
        logger,
    ));
    let tool_disposer = match ctx.tools().register_tool(Arc::clone(&tool)) {
        Ok(disposer) => disposer,
        Err(error) => {
            prompt_disposer();
            return Err(error);
        }
    };

    Ok(WorkflowPluginHandle {
        tool,
        disposers: Mutex::new(vec![prompt_disposer, tool_disposer]),
    })
}
