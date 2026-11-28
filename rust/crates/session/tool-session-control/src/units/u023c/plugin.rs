//! Cordis plugin activation for the Session message tool.

use super::facades::{SessionControllerHandle, ToolRegistryHandle, WorkspaceRegistryHandle};
use super::tool::{NAME, SessionSendMessageTool};
use anyhow::anyhow;
use async_trait::async_trait;
use dsh_cordis::{Context, Plugin};

/// Cordis plugin equivalent of the TypeScript function plugin.
pub struct ToolSessionControlPlugin;

impl ToolSessionControlPlugin {
    pub const fn new() -> Self {
        Self
    }
}

impl Default for ToolSessionControlPlugin {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Plugin for ToolSessionControlPlugin {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
        let tools = ctx
            .get::<ToolRegistryHandle>("tools")
            .ok_or_else(|| anyhow!("{NAME} requires injected service tools"))?;
        let session_controller = ctx
            .get::<SessionControllerHandle>("sessionController")
            .ok_or_else(|| anyhow!("{NAME} requires injected service sessionController"))?;
        let workspace_registry = ctx
            .get::<WorkspaceRegistryHandle>("workspaceRegistry")
            .ok_or_else(|| anyhow!("{NAME} requires injected service workspaceRegistry"))?;

        let tool = SessionSendMessageTool::new(
            (*session_controller).clone(),
            (*workspace_registry).clone(),
        );
        let registration = tools
            .register_session_send_message(tool)
            .map_err(|message| anyhow!("failed to register session_send_message: {message}"))?;
        ctx.effect(move || async move {
            registration.dispose();
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u023c::facades::{
        ResolveAgentFuture, ResolveAgentResult, SessionControllerFacade, ToolRegistrationHandle,
        ToolRegistryFacade, WorkspaceRegistryFacade,
    };
    use dsh_cordis::{Plugin, Runtime};
    use dsh_core::ids::SessionId;
    use std::sync::{Arc, Mutex};

    struct Controller;

    impl SessionControllerFacade for Controller {
        fn resolve_agent(&self, session_id: SessionId) -> ResolveAgentFuture {
            Box::pin(async move {
                ResolveAgentResult::error(super::super::errors::RemoteError::session_not_found(
                    session_id.as_str(),
                ))
            })
        }
    }

    struct Workspace;

    impl WorkspaceRegistryFacade for Workspace {
        fn archived_session_ids(&self) -> Vec<SessionId> {
            Vec::new()
        }
    }

    struct Registry {
        registered: Arc<Mutex<bool>>,
    }

    struct Registration {
        registered: Arc<Mutex<bool>>,
    }

    impl ToolRegistrationHandle for Registration {
        fn dispose(self: Box<Self>) {
            *self.registered.lock().unwrap() = false;
        }
    }

    impl ToolRegistryFacade for Registry {
        fn register_session_send_message(
            &self,
            _tool: SessionSendMessageTool,
        ) -> Result<Box<dyn ToolRegistrationHandle>, String> {
            *self.registered.lock().unwrap() = true;
            Ok(Box::new(Registration {
                registered: self.registered.clone(),
            }))
        }
    }

    struct Services {
        registered: Arc<Mutex<bool>>,
    }

    #[async_trait]
    impl Plugin for Services {
        fn name(&self) -> &'static str {
            "test-services"
        }

        async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
            ctx.provide(
                "tools",
                Arc::new(ToolRegistryHandle::new(Arc::new(Registry {
                    registered: self.registered.clone(),
                }))),
            )?;
            ctx.provide(
                "sessionController",
                Arc::new(SessionControllerHandle::new(Arc::new(Controller))),
            )?;
            ctx.provide(
                "workspaceRegistry",
                Arc::new(WorkspaceRegistryHandle::new(Arc::new(Workspace))),
            )?;
            Ok(())
        }
    }

    #[tokio::test]
    async fn plugin_registers_the_tool_and_unload_disposes_registration() {
        let registered = Arc::new(Mutex::new(false));
        let mut runtime = Runtime::new();
        runtime
            .mount(&Services {
                registered: registered.clone(),
            })
            .await
            .unwrap();
        runtime
            .mount(&ToolSessionControlPlugin::new())
            .await
            .unwrap();
        assert!(*registered.lock().unwrap());
        runtime.shutdown().await;
        assert!(!*registered.lock().unwrap());
    }
}
